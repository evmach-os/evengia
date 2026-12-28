//! Combate: ataque corpo a corpo com janela de acerto, tiro por raio e por projétil, munição e
//! recarga, dano por tipo com resistência, equipe, invulnerabilidade, empurrão, morte e saque.

use super::GameRuntime;
use super::exec::Ctx;
use super::fisica::{Acerto, Capsula, capsula};
use super::jog::{Deslize, EstadoLuta, Golpe, PedidoAtaque, ProjetilVivo, Recarga};
use super::visoes::CombateView;
use crate::error::GameError;
use crate::rules::{ArmaDef, ExplosaoDef, FicaCorpo, GameRules, Modelo, ModoArma};
use glam::{Quat, Vec3};
use sim_core::{Aabb, Dim, Transform};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use world::quadro::{NaMao, QuadroMundo};
use world::scene::TipoCorpo;
use world::{EntityKind, Scene, SceneEntity, SceneOp, Value, ValueMap, World, WorldEvent};

/// Massa equivalente de um golpe: `empurrao` (m/s) vira impulso num corpo rígido, kg.
const MASSA_IMPACTO: f32 = 5.0;

/// Um dano a aplicar.
#[derive(Clone, Debug, Default)]
pub(crate) struct Ferimento<'a> {
    pub quantidade: f32,
    pub tipo: &'a str,
    pub autor: &'a str,
    pub arma: &'a str,
    pub ponto: Vec3,
    pub empurrao: Vec3,
    /// Acerto na cabeça.
    pub critico: bool,
}

fn vetor(p: &ValueMap, k: &str) -> Option<Vec3> {
    p.get(k).and_then(Value::as_vec3).filter(|v| v.is_finite())
}

impl GameRuntime {
    fn luta(&mut self, id: &str) -> &mut EstadoLuta {
        self.jog.lutas.entry(id.to_string()).or_default()
    }

    /// Lê do prefab, ou da entidade-modelo, o objeto de cada arma.
    pub(crate) fn preparar_armas(&mut self, w: &mut World<GameRules>) {
        let faltam: Vec<(String, Modelo)> = w
            .game
            .armas
            .iter()
            .filter_map(|a| Some((a.id.clone(), a.modelo.clone()?)))
            .filter(|(id, m)| self.armas_na_mao.get(id).is_none_or(|v| v.0 != *m))
            .collect();
        for (id, modelo) in faltam {
            let achado = match &modelo {
                Modelo::Prefab { caminho, params } => {
                    let e = SceneEntity::new(
                        "_",
                        EntityKind::Prefab {
                            caminho: caminho.clone(),
                            params: params.clone(),
                            overrides: BTreeMap::new(),
                        },
                    );
                    let cena = Scene {
                        seed: w.scene.seed,
                        ..Scene::default()
                    };
                    match w.prefab_library().expand(&e, &cena) {
                        Ok(x) => x.entidades.into_iter().find_map(|e| match e.kind {
                            EntityKind::Modelo(m) => Some(m),
                            _ => None,
                        }),
                        Err(e) => {
                            tracing::warn!("arma '{id}' na mão: {e}");
                            None
                        }
                    }
                }
                Modelo::Entidade { id } => match w.defs.get(id).map(|d| &d.kind) {
                    Some(EntityKind::Modelo(m)) => Some(m.clone()),
                    _ => None,
                },
            };
            self.armas_na_mao
                .insert(id, (modelo, achado.map(|m| Arc::new(*m))));
        }
    }

    /// Diz ao quadro que arma cada combatente tem na mão. Quem não tem nenhuma arma com `modelo` fica com o que o
    /// próprio corpo traz.
    pub(crate) fn publicar_armas(&self, w: &World<GameRules>, q: &mut QuadroMundo) {
        if self.armas_na_mao.is_empty() {
            return;
        }
        for m in &mut q.modelos {
            let id = match q.entidades.lista.get(m.entidade as usize) {
                Some(e) if m.def.personagem.is_some() => e.id.as_str(),
                _ => continue,
            };
            let ganhas = self.jog.lutas.get(id).map(|l| l.ganhas.as_slice());
            let mut todas = self
                .combatente(w, id)
                .map(|c| c.armas.as_slice())
                .into_iter()
                .chain(ganhas)
                .flatten();
            if !todas.any(|a| self.armas_na_mao.contains_key(a)) {
                continue;
            }
            let arma = self.arma_de(w, id);
            m.na_mao = Some(NaMao {
                objeto: arma
                    .and_then(|a| self.armas_na_mao.get(&a.id))
                    .and_then(|v| v.1.clone()),
                de_tiro: arma.is_some_and(|a| !matches!(a.modo, ModoArma::CorpoACorpo { .. })),
            });
        }
    }

    /// Armas que a entidade pode empunhar agora (as da regra e as ganhas, com o item exigido).
    pub(crate) fn armas_de(&self, w: &World<GameRules>, id: &str) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let da_regra = self.combatente(w, id).map(|c| c.armas.as_slice());
        let ganhas = self.jog.lutas.get(id).map(|l| l.ganhas.as_slice());
        for a in da_regra.into_iter().chain(ganhas).flatten() {
            let pode = w
                .game
                .arma(a)
                .is_some_and(|d| d.item.as_ref().is_none_or(|i| self.item_count(id, i) > 0));
            if pode && !out.contains(a) {
                out.push(a.clone());
            }
        }
        out
    }

    /// Arma empunhada.
    pub(crate) fn arma_de<'a>(&self, w: &'a World<GameRules>, id: &str) -> Option<&'a ArmaDef> {
        let armas = self.armas_de(w, id);
        let atual = self.jog.lutas.get(id).and_then(|l| l.arma.as_ref());
        let qual = atual.filter(|a| armas.contains(a)).or(armas.first())?;
        w.game.arma(qual)
    }

    fn pente(&self, id: &str, a: &ArmaDef) -> Option<u32> {
        let m = a.municao.as_ref()?;
        let l = self.jog.lutas.get(id);
        Some(
            l.and_then(|l| l.pentes.get(&a.id).copied())
                .unwrap_or(m.pente),
        )
    }

    fn reserva(&self, id: &str, a: &ArmaDef) -> Option<u32> {
        let m = a.municao.as_ref()?;
        (!m.item.is_empty()).then(|| self.item_count(id, &m.item))
    }

    /// Visão de combate para a HUD.
    pub fn combat_view(&self, w: &World<GameRules>, id: &str) -> Option<CombateView> {
        let e = w.entity(id)?;
        let regra = self.combatente(w, id);
        let vida_max = e
            .props
            .get("vida_max")
            .and_then(Value::as_f32)
            .or(regra.map(|c| c.vida))
            .unwrap_or(w.game.respawn.vida);
        let vida = e
            .props
            .get("vida")
            .and_then(Value::as_f32)
            .unwrap_or(if e.vivo { vida_max } else { 0.0 });
        let agora = w.sim.time;
        let l = self.jog.lutas.get(id);
        let arma = self.arma_de(w, id);
        Some(CombateView {
            entidade: id.to_string(),
            vida,
            vida_max,
            arma: arma.map(|a| a.id.clone()).unwrap_or_default(),
            arma_nome: arma
                .map(|a| if a.nome.is_empty() { &a.id } else { &a.nome })
                .cloned()
                .unwrap_or_default(),
            pente: arma.and_then(|a| self.pente(id, a)),
            reserva: arma.and_then(|a| self.reserva(id, a)),
            recarga: l.and_then(|l| l.recarga.as_ref()).map(|r| {
                (((agora - r.inicio) / (r.fim - r.inicio).max(1e-6)) as f32).clamp(0.0, 1.0)
            }),
            folego: self.folego(w, id),
            estados: self.status_of(w, id),
            defendendo: l.is_some_and(|l| l.defende_desde.is_some()),
            invulneravel: l.is_some_and(|l| l.invulneravel_ate > agora),
            armas: self.armas_de(w, id),
        })
    }

    /// Guarda um aperto de ataque (o passo o executa quando a arma estiver pronta).
    pub(crate) fn pedir_ataque(&mut self, id: &str, p: &ValueMap) {
        self.luta(id).pedido = Some(PedidoAtaque {
            alvo: p
                .get("alvo")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            origem: vetor(p, "origem"),
            direcao: vetor(p, "direcao"),
        });
    }

    /// Atualiza a direção do olhar pela ação `olhar` (mesma convenção da navegação).
    pub(crate) fn ouvir_olhar(&mut self, w: &World<GameRules>, id: &str, p: &ValueMap) {
        let num = |k: &str| p.get(k).and_then(Value::as_f32).filter(|x| x.is_finite());
        let atual = self.olhar_de(w, id);
        let alvo = p
            .get("alvo")
            .and_then(Value::as_str)
            .and_then(|a| capsula(w, a, self.combatente(w, a)))
            .map(|c| c.centro());
        let dir = if let Some(q) = vetor(p, "ponto").or(alvo) {
            let eu = capsula(w, id, self.combatente(w, id)).map_or(q, |c| c.olhos());
            (q - eu).normalize_or(atual)
        } else {
            let (y0, p0) = (
                (-atual.x).atan2(atual.z).to_degrees(),
                (-atual.y).clamp(-1.0, 1.0).asin().to_degrees(),
            );
            let y = num("yaw").unwrap_or(y0) + num("delta_yaw").unwrap_or(0.0);
            let pt =
                (num("pitch").unwrap_or(p0) + num("delta_pitch").unwrap_or(0.0)).clamp(-89.0, 89.0);
            glam::Quat::from_rotation_y(-y.to_radians())
                * glam::Quat::from_rotation_x(pt.to_radians())
                * Vec3::Z
        };
        self.jog.olhares.insert(id.to_string(), dir);
    }

    /// Empunha uma arma. Fora da lista da entidade, só com `ganhar`.
    pub(crate) fn equipar(
        &mut self,
        w: &mut World<GameRules>,
        id: &str,
        arma: &str,
        ganhar: bool,
    ) -> Result<(), GameError> {
        if w.game.arma(arma).is_none() {
            return Err(GameError::NaoExiste("arma", arma.to_string()));
        }
        let tem = |r: &Self| r.armas_de(w, id).iter().any(|a| a == arma);
        if !tem(self) && ganhar {
            self.luta(id).ganhas.push(arma.to_string());
        }
        if !tem(self) {
            return Err(GameError::Outro(format!("'{id}' não tem a arma '{arma}'")));
        }
        if self.arma_de(w, id).is_some_and(|a| a.id == arma) && !ganhar {
            return Ok(());
        }
        let l = self.luta(id);
        l.arma = Some(arma.to_string());
        l.recarga = None;
        l.golpe = None;
        w.emit(WorldEvent::new("combat.equip", id, "").with("arma", arma));
        Ok(())
    }

    /// Passa para a próxima arma (ou a anterior).
    pub(crate) fn trocar_arma(&mut self, w: &mut World<GameRules>, id: &str, passo: i32) {
        let armas = self.armas_de(w, id);
        if armas.len() < 2 {
            return;
        }
        let atual = self.arma_de(w, id).map(|a| a.id.clone());
        let i = armas
            .iter()
            .position(|a| Some(a) == atual.as_ref())
            .unwrap_or(0) as i32;
        let nova = armas[(i + passo).rem_euclid(armas.len() as i32) as usize].clone();
        if let Err(e) = self.equipar(w, id, &nova, false) {
            self.erro(w, id, e.to_string());
        }
    }

    /// Começa a recarregar. `false` = não precisa ou não há munição.
    pub(crate) fn recarregar(&mut self, w: &mut World<GameRules>, id: &str) -> bool {
        let Some(a) = self.arma_de(w, id).cloned() else {
            return false;
        };
        let Some(m) = a.municao.clone() else {
            return false;
        };
        let cheio = self.pente(id, &a).is_some_and(|p| p >= m.pente);
        let sem = self.reserva(id, &a) == Some(0);
        if cheio || sem || self.luta(id).recarga.is_some() {
            return false;
        }
        let agora = w.sim.time;
        self.luta(id).recarga = Some(Recarga {
            arma: a.id.clone(),
            inicio: agora,
            fim: agora + m.recarga_s.max(0.0) as f64,
        });
        w.emit(
            WorldEvent::new("combat.reload", id, "")
                .with("arma", a.id.as_str())
                .with("segundos", m.recarga_s),
        );
        if !a.clipe_recarga.is_empty() {
            self.animar(w, id, &a.clipe_recarga, 1.0, 1.0, false);
        }
        if let Some(s) = &a.som_recarga {
            let p = w.entity_position(id);
            self.tocar_som(w, s, id, p, 1.0, 1.0);
        }
        true
    }

    fn terminar_recarga(&mut self, w: &mut World<GameRules>, id: &str) {
        let agora = w.sim.time;
        let Some(r) = self.luta(id).recarga.clone() else {
            return;
        };
        if agora + 1e-9 < r.fim {
            return;
        }
        self.luta(id).recarga = None;
        let Some(a) = w.game.arma(&r.arma).cloned() else {
            return;
        };
        let Some(m) = &a.municao else {
            return;
        };
        let tem = self.pente(id, &a).unwrap_or(0);
        let falta = m.pente.saturating_sub(tem);
        let entra = if m.item.is_empty() {
            falta
        } else {
            self.tirar_item(w, id, &m.item, falta)
        };
        self.luta(id).pentes.insert(a.id.clone(), tem + entra);
        w.emit(
            WorldEvent::new("combat.reloaded", id, "")
                .with("arma", a.id.as_str())
                .with("pente", (tem + entra) as i64),
        );
    }

    /// Direção de um golpe corpo a corpo: para a frente do corpo ou, se houver um adversário quase ao alcance
    /// num arco de 100 graus para cada lado, para o mais perto dele. `None` = sem corpo com frente.
    fn mira_do_golpe(
        &self,
        w: &World<GameRules>,
        id: &str,
        eu: &Capsula,
        alcance: f32,
    ) -> Option<Vec3> {
        const FOLGA: f32 = 0.8;
        let e = w.entity(id)?;
        let frente = if w.scene.dim == Dim::D2 || !super::fisica::movida_pelo_rigido(w, id) {
            self.olhar_de(w, id)
        } else {
            e.transform.rotation * Vec3::NEG_Z
        };
        let frente = Vec3::new(frente.x, 0.0, frente.z).try_normalize()?;
        let equipe = self.combatente(w, id).map(|c| c.equipe().to_string());
        w.entities
            .values()
            .filter(|o| o.vivo && o.id != id)
            .filter_map(|o| {
                let def = self.combatente(w, &o.id)?;
                if equipe.as_deref() == Some(def.equipe()) {
                    return None;
                }
                let c = capsula(w, &o.id, Some(def))?;
                let ate = c.centro() - eu.centro();
                let plano = Vec3::new(ate.x, 0.0, ate.z);
                let dist = plano.length() - eu.raio - c.raio;
                let dir = plano.try_normalize()?;
                let na_frente = dir.dot(frente) > 100.0_f32.to_radians().cos();
                (dist <= alcance + FOLGA && na_frente).then_some((dist, dir))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, d)| d)
            .or(Some(frente))
    }

    /// Ataca agora, se a arma estiver pronta. Devolve se atacou.
    pub(crate) fn atacar(
        &mut self,
        w: &mut World<GameRules>,
        id: &str,
        pedido: &PedidoAtaque,
        erro_graus: f32,
    ) -> bool {
        let agora = w.sim.time;
        if !w.entity(id).is_some_and(|e| e.vivo) {
            return false;
        }
        let Some(a) = self.arma_de(w, id).cloned() else {
            return false;
        };
        {
            let l = self.luta(id);
            if l.recarga.is_some()
                || l.golpe.is_some()
                || agora + 1e-9 < l.pronto_em.max(l.esquiva_ate)
            {
                return false;
            }
        }
        if self.folego(w, id).is_some_and(|(v, _)| v < a.folego) {
            return false;
        }
        if let Some(p) = self.pente(id, &a) {
            if p == 0 {
                self.luta(id).pronto_em = agora + a.cadencia_s.max(0.2) as f64;
                w.emit(WorldEvent::new("combat.dry", id, "").with("arma", a.id.as_str()));
                if let Some(s) = &a.som_vazia {
                    let pos = w.entity_position(id);
                    self.tocar_som(w, s, id, pos, 1.0, 1.0);
                }
                if a.municao.as_ref().is_some_and(|m| m.automatica) {
                    self.recarregar(w, id);
                }
                return false;
            }
            self.luta(id).pentes.insert(a.id.clone(), p - 1);
        }
        self.gastar_folego(w, id, a.folego);
        // quem ataca abre mão do respiro da volta
        if self.em_respiro(w, id) {
            self.persistente.respiro_ate = None;
        }
        // atacar abre a guarda
        self.luta(id).defende_desde = None;
        let Some(eu) = capsula(w, id, self.combatente(w, id)) else {
            return false;
        };
        let d2 = w.scene.dim == Dim::D2;
        let alvo = pedido.alvo.strip_prefix('/').unwrap_or(&pedido.alvo);
        let centro_alvo = capsula(w, alvo, self.combatente(w, alvo)).map(|c| c.centro());
        // golpe de mão do jogador: a direção que chega é a da câmera, mas quem bate é o corpo
        let corpo = match (&a.modo, pedido.direcao) {
            (ModoArma::CorpoACorpo { alcance, .. }, Some(d)) if centro_alvo.is_none() => {
                Some(self.mira_do_golpe(w, id, &eu, *alcance).unwrap_or(d))
            }
            _ => None,
        };
        let olhar = corpo
            .or(pedido.direcao)
            .or_else(|| centro_alvo.map(|c| c - eu.olhos()))
            .and_then(Vec3::try_normalize)
            .unwrap_or_else(|| self.olhar_de(w, id));
        // boca no referencial do olhar horizontal
        let frente = Vec3::new(olhar.x, 0.0, olhar.z).normalize_or(Vec3::Z);
        let direita = frente.cross(Vec3::Y);
        let mut boca = eu.pes + direita * a.boca.x + Vec3::Y * a.boca.y + frente * a.boca.z;
        if d2 {
            boca.z = w.scene.sim.plane_z;
        }
        let nada = BTreeSet::new();
        // parede entre o corpo e a boca: atira de dentro do corpo
        if !self.linha_livre(w, eu.centro(), boca, id, "") {
            boca = eu.mais_perto(boca);
        }
        // mira pela câmera: o ponto que ela vê é para onde a arma aponta
        let mirado = match (pedido.origem, pedido.direcao) {
            // golpe de mão sai do corpo: com o adversário encostado a mão já passou do centro dele, e mirar dali
            // vira o golpe para o lado ou para trás
            _ if matches!(a.modo, ModoArma::CorpoACorpo { .. }) => None,
            (Some(o), Some(d)) => {
                let alcance = 200.0;
                let d = d.normalize_or(olhar);
                Some(
                    self.raio_jogo(w, o, d, alcance, 0.0, id, &nada)
                        .map_or(o + d * alcance, |h| h.ponto),
                )
            }
            _ => centro_alvo,
        };
        let mut dir = mirado
            .map(|m| m - boca)
            .filter(|v| v.dot(olhar) > 0.0)
            .and_then(Vec3::try_normalize)
            .unwrap_or(olhar);
        if d2 {
            dir.z = 0.0;
            dir = dir.normalize_or(Vec3::X);
        }
        let dir = self.dispersar(dir, erro_graus, d2);
        self.luta(id).pronto_em = agora + a.cadencia_s.max(0.0) as f64;
        let pente = self.pente(id, &a).map_or(-1, i64::from);
        w.emit(
            WorldEvent::new("combat.attack", id, alvo)
                .with("arma", a.id.as_str())
                .with("pente", pente)
                .with("ponto", boca)
                .with("direcao", dir),
        );
        if !a.clipe.is_empty() {
            self.animar(w, id, &a.clipe, 1.0, 1.0, false);
        }
        if let Some(s) = &a.som {
            self.tocar_som(w, s, id, Some(boca), 1.0, 1.0);
        }
        let c = Ctx::de(format!("arma:{}", a.id))
            .com_ator(Some(id.to_string()))
            .com_alvo(Some(alvo.to_string()));
        self.executar(w, &a.ao_atacar, &c);
        let mirando = w
            .acoes
            .get(id)
            .and_then(|m| m.get("mirar"))
            .is_some_and(|x| x.valor >= 0.5);
        let fator = if mirando { a.mira.max(0.0) } else { 1.0 };
        match &a.modo {
            ModoArma::CorpoACorpo { .. } => {
                self.luta(id).golpe = Some(Golpe {
                    arma: a.id.clone(),
                    inicio: agora,
                    direcao: dir,
                    atingidos: BTreeSet::new(),
                });
            }
            ModoArma::Raio {
                alcance,
                dispersao_graus,
                chumbos,
            } => {
                for _ in 0..(*chumbos).max(1) {
                    let d = self.dispersar(dir, dispersao_graus * fator, d2);
                    let hit = self.raio_jogo(w, boca, d, *alcance, 0.0, id, &nada);
                    let Some(h) = hit else {
                        continue;
                    };
                    match &h.entidade {
                        Some(e) => self.acertar(w, &a, id, e, h.ponto, d),
                        None => self.marcar_cenario(w, &a, id, &h, d),
                    }
                }
            }
            ModoArma::Projetil {
                projetil,
                dispersao_graus,
                chumbos,
            } => {
                for _ in 0..(*chumbos).max(1) {
                    let d = self.dispersar(dir, dispersao_graus * fator, d2);
                    self.lancar(w, &a, projetil, id, boca, d);
                }
            }
        }
        true
    }

    fn acertar(
        &mut self,
        w: &mut World<GameRules>,
        a: &ArmaDef,
        autor: &str,
        alvo: &str,
        ponto: Vec3,
        dir: Vec3,
    ) {
        let plano = Vec3::new(dir.x, 0.0, dir.z).normalize_or_zero();
        let na_cabeca = a.cabeca != 1.0
            && !matches!(a.modo, ModoArma::CorpoACorpo { .. })
            && capsula(w, alvo, self.combatente(w, alvo))
                .is_some_and(|c| ponto.y >= c.pes.y + c.altura * 0.82);
        let feriu = self.ferir(
            w,
            alvo,
            &Ferimento {
                quantidade: a.dano * if na_cabeca { a.cabeca } else { 1.0 },
                critico: na_cabeca,
                tipo: &a.tipo_dano,
                autor,
                arma: &a.id,
                ponto,
                empurrao: plano * a.empurrao,
            },
        );
        if !feriu {
            return;
        }
        if let Some(s) = &a.som_acerto {
            self.tocar_som(w, s, alvo, Some(ponto), 1.0, 1.0);
        }
        let c = Ctx::de(format!("arma:{}", a.id))
            .com_ator(Some(autor.to_string()))
            .com_alvo(Some(alvo.to_string()));
        self.executar(w, &a.ao_acertar, &c);
    }

    /// Tiro no cenário: evento para efeitos e um empurrão na partícula atingida.
    fn marcar_cenario(
        &mut self,
        w: &mut World<GameRules>,
        a: &ArmaDef,
        autor: &str,
        h: &Acerto,
        dir: Vec3,
    ) {
        let (ponto, normal, particula) = (h.ponto, h.normal, h.particula);
        if let Some(id) = &h.corpo {
            w.impulso_em(id, dir * a.empurrao * MASSA_IMPACTO, Some(ponto));
        }
        let mut ev = WorldEvent::new("combat.impact", autor, "")
            .with("arma", a.id.as_str())
            .with("ponto", ponto)
            .with("normal", normal)
            .with("direcao", dir)
            .with("tipo", a.tipo_dano.as_str())
            .with("material", h.material.as_str());
        if let Some(id) = &h.corpo {
            ev.alvo.clone_from(id);
        }
        if let Some(i) = particula {
            let k = i as usize;
            if w.sim.particles.inv_mass[k] > 0.0 {
                let m = w.sim.particles.mass(i);
                w.sim.wake(i);
                w.sim.apply_impulse(i, dir * a.empurrao * m);
            }
        }
        w.emit(ev);
    }

    /// Aplica dano com todas as regras. Devolve se feriu.
    pub(crate) fn ferir(
        &mut self,
        w: &mut World<GameRules>,
        alvo: &str,
        f: &Ferimento<'_>,
    ) -> bool {
        let agora = w.sim.time;
        let Some(e) = w.entity(alvo) else {
            return false;
        };
        if !e.vivo || !f.quantidade.is_finite() || f.quantidade <= 0.0 {
            return false;
        }
        let regra = self.combatente(w, alvo).cloned();
        let mut quantidade = f.quantidade;
        let mut bloqueio = None;
        if let Some(r) = &regra {
            quantidade *= r.resistencias.get(f.tipo).copied().unwrap_or(1.0).max(0.0);
            let mesma = f.autor != alvo
                && self
                    .combatente(w, f.autor)
                    .is_some_and(|x| x.equipe() == r.equipe());
            if mesma {
                bloqueio = Some("equipe");
            } else if quantidade <= 0.0 {
                bloqueio = Some("imune");
            }
        }
        if self
            .jog
            .lutas
            .get(alvo)
            .is_some_and(|l| l.invulneravel_ate > agora + 1e-9)
        {
            bloqueio = bloqueio.or(Some("invulneravel"));
        }
        // só segura golpe de adversário: queda, lava e fome continuam valendo
        if f.autor != alvo && self.combatente(w, f.autor).is_some() && self.em_respiro(w, alvo) {
            bloqueio = bloqueio.or(Some("respiro"));
        }
        if let Some(m) = bloqueio {
            w.emit(
                WorldEvent::new("combat.blocked", f.autor, alvo)
                    .with("motivo", m)
                    .with("arma", f.arma),
            );
            return false;
        }
        quantidade *= self.fator_de_dano(w, alvo) * Self::fator_molhado(w, alvo, f.tipo);
        if let Some(passa) = self.defender(w, alvo, f) {
            quantidade *= passa;
            if quantidade <= 0.0 {
                return false;
            }
        }
        {
            let l = self.luta(alvo);
            l.ultimo_dano = Some(agora);
            l.ultimo_autor = f.autor.to_string();
            l.golpe_sofrido = Some(super::jog::GolpeSofrido {
                arma: f.arma.to_string(),
                tipo: f.tipo.to_string(),
                ponto: f.ponto,
                velocidade: f.empurrao,
                critico: f.critico,
            });
            if let Some(r) = &regra {
                l.invulneravel_ate = agora + r.invulneravel_s.max(0.0) as f64;
            }
        }
        // por onde o golpe veio: a força dele; sem força, de quem atacou para o ponto atingido
        let direcao = f
            .empurrao
            .try_normalize()
            .or_else(|| {
                let de = w.entity_position(f.autor).filter(|_| f.autor != alvo)?;
                let d = f.ponto - de;
                Vec3::new(d.x, 0.0, d.z).try_normalize()
            })
            .unwrap_or(Vec3::ZERO);
        let causa = if f.autor.is_empty() { f.tipo } else { f.autor };
        self.dano(w, alvo, quantidade, causa);
        let vida = w
            .entity(alvo)
            .and_then(|e| e.props.get("vida").and_then(Value::as_f32))
            .unwrap_or(0.0);
        w.emit(
            WorldEvent::new("combat.hit", f.autor, alvo)
                .with("arma", f.arma)
                .with("dano", quantidade)
                .with("tipo", f.tipo)
                .with("ponto", f.ponto)
                .with("direcao", direcao)
                .with("critico", f.critico)
                .with("vida", vida),
        );
        let receptivo = regra.as_ref().map_or(1.0, |r| r.empurravel.max(0.0));
        self.empurrar(w, alvo, f.empurrao * receptivo);
        if let Some(r) = &regra {
            let c = Ctx::de(format!("combatente:{}", r.id))
                .com_ator(Some(alvo.to_string()))
                .com_alvo(Some(f.autor.to_string()));
            self.executar(w, &r.ao_sofrer, &c);
        }
        true
    }

    /// Morte de um combatente (chamada uma vez por morte): efeitos, saque e sumiço.
    pub(crate) fn morte_de_combatente(&mut self, w: &mut World<GameRules>, id: &str) {
        let regra = self.combatente(w, id).cloned();
        let autor = {
            let l = self.luta(id);
            l.golpe = None;
            l.recarga = None;
            l.pedido = None;
            l.ultimo_autor.clone()
        };
        let Some(r) = regra else {
            return;
        };
        let agora = w.sim.time;
        let fica = if r.sumir_apos_s >= 0.0 {
            FicaCorpo::Segundos(r.sumir_apos_s)
        } else {
            r.corpo.fica
        };
        {
            let l = self.luta(id);
            l.morto_em = Some(agora);
            l.sumir_em = match fica {
                FicaCorpo::Sempre => None,
                FicaCorpo::Segundos(s) => Some(agora + f64::from(s.max(0.0))),
                FicaCorpo::Some => Some(agora),
            };
        }
        let golpe = self.anunciar_morte(w, id, &autor);
        let eixo = self.cair(w, id, golpe);
        if r.corpo.solta_arma {
            self.soltar_arma(w, id, eixo);
        }
        if !autor.is_empty() && autor != id {
            for p in &r.saque {
                self.guardar_item(w, &autor, &p.item, p.quantidade, true);
            }
        }
        let c = Ctx::de(format!("combatente:{}", r.id))
            .com_ator(Some(id.to_string()))
            .com_alvo(Some(autor));
        self.executar(w, &r.ao_morrer, &c);
    }

    /// `combat.death`: por onde e com que força caiu. O boneco articulado parte daqui.
    fn anunciar_morte(&mut self, w: &mut World<GameRules>, id: &str, autor: &str) -> Vec3 {
        let g = self.jog.lutas.get(id).and_then(|l| l.golpe_sofrido.clone());
        let centro = capsula(w, id, self.combatente(w, id)).map_or(Vec3::ZERO, |c| c.centro());
        let de = w.entity_position(autor).filter(|_| autor != id);
        let queda = g
            .as_ref()
            .map(|g| g.velocidade)
            .filter(|v| v.length() > 0.05)
            .or_else(|| de.map(|p| centro - p))
            .and_then(Vec3::try_normalize)
            .unwrap_or_else(|| -self.olhar_de(w, id));
        let forca = g.as_ref().map_or(0.0, |g| g.velocidade.length()).max(1.5);
        w.emit(
            WorldEvent::new("combat.death", id, autor)
                .with("direcao", queda)
                .with("velocidade", queda * forca)
                .with("ponto", g.as_ref().map_or(centro, |g| g.ponto))
                .with("arma", g.as_ref().map_or("", |g| g.arma.as_str()))
                .with("tipo", g.as_ref().map_or("", |g| g.tipo.as_str()))
                .with("critico", g.is_some_and(|g| g.critico)),
        );
        queda
    }

    /// Escolhe como o corpo cai e devolve para onde fica a cabeça: na direção do golpe, com um pouco de sorteio,
    /// evitando parede. Se nenhum lado tem espaço, o corpo recua enquanto cai.
    ///
    /// São clipes prontos (`morrer`, de costas; `morrer_frente`, `morrer_direita`, `morrer_esquerda`). Modelo que só
    /// tem `morrer` usa esse. O boneco articulado substitui isto.
    fn cair(&mut self, w: &mut World<GameRules>, id: &str, golpe: Vec3) -> Vec3 {
        let o = self.olhar_de(w, id);
        let frente = Vec3::new(o.x, 0.0, o.z).normalize_or(Vec3::NEG_Z);
        let direita = frente.cross(Vec3::Y);
        let Some(c) = capsula(w, id, self.combatente(w, id)).filter(|_| w.e_personagem(id)) else {
            return -frente;
        };
        let golpe = Vec3::new(golpe.x, 0.0, golpe.z).normalize_or(-frente);
        // do quadril até a cabeça e até os pés, deitado
        let (cabeca, pes) = (c.altura * 0.56, c.altura * 0.54);
        let quadril = c.pes + Vec3::Y * (c.altura * 0.22);
        let falta = |w: &World<GameRules>, d: Vec3, precisa: f32| {
            w.raio(quadril, d, precisa, &[id])
                .map_or(0.0, |h| precisa - h.distancia)
        };
        let mut melhor: Option<(f32, &str, Vec3, Vec3)> = None;
        for (clipe, eixo) in [
            ("morrer", -frente),
            ("morrer_frente", frente),
            ("morrer_direita", direita),
            ("morrer_esquerda", -direita),
        ] {
            let (fc, fp) = (falta(w, eixo, cabeca), falta(w, -eixo, pes));
            let nota = eixo.dot(golpe) + self.estado.rng.next_f32() * 0.7 - (fc + fp) * 4.0;
            if melhor.as_ref().is_none_or(|m| nota > m.0) {
                melhor = Some((nota, clipe, eixo, eixo * (fp - fc)));
            }
        }
        let Some((_, clipe, eixo, recuo)) = melhor else {
            return -frente;
        };
        let eixo = if w.tocar_animacao(id, clipe, 1.0, false) {
            eixo
        } else {
            -frente
        };
        let jogador = crate::regiao::jogador_id(w).as_deref() == Some(id);
        if !jogador
            && recuo.length() > 0.03
            && w.no_chao(id) == Some(true)
            && let Some(de) = w.entity_position(id)
        {
            let d = Deslize {
                de,
                ate: de + recuo.clamp_length_max(0.9),
                inicio: w.sim.time,
                segundos: 0.5,
            };
            self.jog.deslizes.insert(id.to_string(), d);
        }
        eixo
    }

    /// A arma empunhada vira um objeto no chão, ao lado do corpo e quase paralela a ele, para não parar em cima.
    /// `eixo` é a direção da cabeça de quem caiu.
    fn soltar_arma(&mut self, w: &mut World<GameRules>, id: &str, eixo: Vec3) {
        let Some((arma, modelo)) = self
            .arma_de(w, id)
            .and_then(|a| Some((a.id.clone(), a.modelo.clone()?)))
        else {
            return;
        };
        let Some(c) = capsula(w, id, self.combatente(w, id)) else {
            return;
        };
        let recuo = self
            .jog
            .deslizes
            .get(id)
            .map_or(Vec3::ZERO, |d| d.ate - d.de);
        let centro = c.pes + recuo + Vec3::Y * (c.altura * 0.35);
        let lado = eixo.cross(Vec3::Y).normalize_or(Vec3::X);
        let livre = |d: Vec3| w.raio(centro, d, 1.3, &[id]).map_or(1.3, |h| h.distancia);
        // a mão da arma é a direita; com parede ali, cai do outro lado
        let mao = self.olhar_de(w, id).cross(Vec3::Y);
        let lado = if lado.dot(mao) < 0.0 { -lado } else { lado };
        let lado = if livre(lado) < 1.0 && livre(-lado) > livre(lado) {
            -lado
        } else {
            lado
        };
        let ponto = centro + lado * (livre(lado) - 0.2).clamp(0.0, 0.75);
        let torto = (self.estado.rng.next_f32() - 0.5) * 50.0;
        let guinada = eixo.x.atan2(eixo.z).to_degrees() + torto;
        let tags = ["arma_solta".to_string()];
        if let Some(nova) =
            self.criar_entidade(w, &format!("{arma}_solta"), &modelo, ponto, guinada, &tags)
        {
            self.caber(w, &nova, id, centro, lado, eixo);
            self.empurrar(w, &nova, lado * 0.3);
            w.emit(WorldEvent::new("combat.drop", id, &nova).with("arma", arma));
        }
    }

    /// A arma que nasceria dentro de um caixote ou da parede vai para o lugar livre mais parecido: criada ali, a física
    /// a tiraria aos trancos, girando dezenas de graus por passo.
    fn caber(
        &mut self,
        w: &mut World<GameRules>,
        id: &str,
        morto: &str,
        centro: Vec3,
        lado: Vec3,
        eixo: Vec3,
    ) {
        let Some((t, mut fora)) = w.entity(id).map(|e| (e.transform, e.filhos.clone())) else {
            return;
        };
        w.sincronizar_consultas();
        if w.cabe(id, &t, &[]) {
            return;
        }
        fora.extend([id.to_string(), morto.to_string()]);
        let fora: Vec<&str> = fora.iter().map(String::as_str).collect();
        let ao_longo = eixo.x.atan2(eixo.z);
        let longe = (t.translation - centro).length();
        for lado in [lado, -lado] {
            // do outro lado de uma parede ninguém a acharia
            let livre = (w.raio(centro, lado, longe, &fora)).map_or(longe, |h| h.distancia);
            for sobe in [0.0, 0.3, 0.6] {
                for d in [longe, 0.5, 0.25, 0.0].into_iter().filter(|d| *d <= livre) {
                    // paralela ao corpo, para um lado e para o outro, e de través
                    for giro in [0.0, 180.0, 20.0, -20.0, 160.0, -160.0, 90.0, -90.0f32] {
                        let nova = Transform {
                            translation: centro + lado * d + Vec3::Y * sobe,
                            rotation: Quat::from_rotation_y(ao_longo + giro.to_radians()),
                            ..t
                        };
                        if w.cabe(id, &nova, &[]) {
                            if let Err(e) = w.move_entity(id, nova) {
                                self.erro(w, id, format!("arma no chão: {e}"));
                            }
                            return;
                        }
                    }
                }
            }
        }
    }

    /// Personagem morto, depois de cair, deixa de barrar jogador, inimigo e projétil.
    ///
    /// O mundo rígido desliga o corpo de quem está encaixado e segue animando: o morto fica encaixado, onde
    /// caiu, no que o sustenta, se isso se move (balsa, elevador), ou num marcador fixo. Quem revive é solto.
    fn deitar_corpos(&mut self, w: &mut World<GameRules>) {
        let agora = w.sim.time;
        let jogador = crate::regiao::jogador_id(w);
        let casos: Vec<(String, bool, Option<f64>)> = self
            .jog
            .lutas
            .iter()
            .filter(|(id, l)| (l.morto_em.is_some() || l.deitado) && jogador.as_ref() != Some(*id))
            .map(|(id, l)| (id.clone(), l.deitado, l.morto_em))
            .collect();
        for (id, deitado, morto_em) in casos {
            let vivo = w.entity(&id).is_some_and(|e| e.vivo);
            if vivo {
                if deitado {
                    w.desencaixar(&id);
                }
                let l = self.luta(&id);
                (l.deitado, l.morto_em) = (false, None);
                continue;
            }
            // ainda recuando da parede: prende depois de chegar
            if deitado || !w.e_personagem(&id) || self.jog.deslizes.contains_key(&id) {
                continue;
            }
            let t = agora - morto_em.unwrap_or(agora);
            let parado =
                w.no_chao(&id) == Some(true) && w.velocidade(&id).is_none_or(|v| v.length() < 1.0);
            // 3 s no ar ou deslizando: solta a passagem assim mesmo
            if t < 0.2 || !(parado || t > 3.0) {
                continue;
            }
            let Some(pose) = w.entity(&id).map(|e| e.transform) else {
                continue;
            };
            let (alvo, local) = match self.apoio_movel(w, &id, pose) {
                Some(x) => x,
                None => match self.cova(w) {
                    Some(cova) => (cova, pose),
                    None => continue,
                },
            };
            if let Err(e) = w.encaixar(&id, &alvo, "", local) {
                self.erro(w, &id, format!("corpo no chão: {e}"));
            }
            self.luta(&id).deitado = true;
        }
    }

    /// O que está embaixo do corpo, se for uma entidade que se move, e a pose dele vista de lá.
    fn apoio_movel(
        &self,
        w: &World<GameRules>,
        id: &str,
        pose: Transform,
    ) -> Option<(String, Transform)> {
        let h = w.raio(pose.translation + Vec3::Y * 0.3, Vec3::NEG_Y, 0.8, &[id])?;
        let movel = match w.defs.get(&h.entidade).map(|d| &d.kind) {
            Some(EntityKind::Modelo(m)) => m
                .fisica
                .as_ref()
                .is_some_and(|f| f.tipo != TipoCorpo::Estatico),
            _ => false,
        };
        let base = w.entity(&h.entidade).filter(|_| movel)?.transform;
        let volta = base.rotation.inverse();
        let mut local = pose;
        local.translation = volta * (pose.translation - base.translation) / base.scale;
        local.rotation = volta * pose.rotation;
        Some((h.entidade, local))
    }

    /// Marcador na origem do mundo em que os corpos ficam presos.
    fn cova(&mut self, w: &mut World<GameRules>) -> Option<String> {
        if let Some(id) = &self.jog.cova
            && w.entities.contains_key(id)
        {
            return Some(id.clone());
        }
        let id = Self::id_livre(w, "corpos_no_chao");
        let entidade = SceneEntity::new(
            &id,
            EntityKind::Marcador {
                tipo: "corpos".into(),
                props: ValueMap::new(),
            },
        );
        if let Err(e) = w.apply_scene_op(&SceneOp::AdicionarEntidade {
            entidade,
            indice: None,
        }) {
            self.erro(w, "corpos", format!("marcador: {e}"));
            return None;
        }
        self.jog.cova = Some(id.clone());
        Some(id)
    }

    /// Corpos demais no chão: some um por vez, do mais antigo, longe dos olhos do jogador.
    fn limpar_corpos(&mut self, w: &mut World<GameRules>) {
        let mut mortos: Vec<(f64, String, u32)> = self
            .jog
            .lutas
            .iter()
            .filter_map(|(id, l)| {
                let r = self.combatente(w, id)?;
                let t = l.morto_em?;
                (l.sumir_em.is_none() && w.entity(id).is_some_and(|e| !e.vivo))
                    .then(|| (t, id.clone(), r.corpo.maximo))
            })
            .collect();
        let Some(limite) = mortos.iter().map(|m| m.2 as usize).min() else {
            return;
        };
        if mortos.len() <= limite {
            return;
        }
        mortos.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        // visto por muito tempo, o excesso cresce até o dobro e aí some de qualquer jeito
        let forcar = mortos.len() > limite * 2;
        let jogador = crate::regiao::jogador_id(w);
        let olho = jogador
            .as_ref()
            .and_then(|j| Some((w.entity_position(j)?, self.olhar_de(w, j))));
        let escolhido = mortos.iter().find(|(_, id, _)| {
            let (Some((de, olhar)), Some(p)) = (olho, w.entity_position(id)) else {
                return true;
            };
            let ate = p - de;
            forcar
                || ate.length() > 40.0
                || (ate.length() > 3.0 && ate.normalize().dot(olhar) < 0.0)
        });
        if let Some((_, id, _)) = escolhido.cloned() {
            self.remover_entidade(w, &id);
            self.jog.lutas.remove(&id);
        }
    }

    // ---- projéteis e explosões ---------------------------------------------------------------

    fn lancar(
        &mut self,
        w: &mut World<GameRules>,
        a: &ArmaDef,
        projetil: &str,
        dono: &str,
        pos: Vec3,
        dir: Vec3,
    ) {
        let Some(d) = w.game.projetil(projetil).cloned() else {
            self.erro(
                w,
                &format!("arma:{}", a.id),
                format!("projétil '{projetil}' não existe"),
            );
            return;
        };
        self.jog.serial += 1;
        let serial = self.jog.serial;
        let entidade = d.modelo.as_ref().and_then(|m| {
            let base = format!("projetil_{serial}");
            self.criar_entidade(w, &base, m, pos, 0.0, &["projetil".to_string()])
        });
        w.emit(
            WorldEvent::new("combat.projectile", dono, "")
                .with("projetil", projetil)
                .with("id", serial as i64)
                .with("ponto", pos)
                .with("direcao", dir),
        );
        self.jog.projeteis.push(ProjetilVivo {
            serial,
            projetil: projetil.to_string(),
            arma: a.id.clone(),
            dono: dono.to_string(),
            pos,
            vel: dir * d.velocidade,
            morre_em: w.sim.time + d.vida_s as f64,
            atingidos: BTreeSet::new(),
            entidade,
        });
    }

    fn mover_projeteis(&mut self, w: &mut World<GameRules>) {
        if self.jog.projeteis.is_empty() {
            return;
        }
        let dt = w.sim.config.dt;
        let g = w.sim.config.gravity;
        let agora = w.sim.time;
        for mut p in std::mem::take(&mut self.jog.projeteis) {
            let (Some(d), Some(a)) = (
                w.game.projetil(&p.projetil).cloned(),
                w.game.arma(&p.arma).cloned(),
            ) else {
                self.sumir_projetil(w, &p);
                continue;
            };
            p.vel += g * d.gravidade * dt;
            let mut resta = p.vel.length() * dt;
            let mut fim = agora >= p.morre_em;
            // vários contatos no mesmo passo: atravessar e quicar
            for _ in 0..4 {
                if fim || resta <= 1e-5 {
                    break;
                }
                let dir = p.vel.normalize_or_zero();
                let Some(h) = self.raio_jogo(w, p.pos, dir, resta, d.raio, &p.dono, &p.atingidos)
                else {
                    p.pos += dir * resta;
                    break;
                };
                p.pos += dir * h.distancia;
                resta -= h.distancia;
                match h.entidade.clone() {
                    Some(alvo) => {
                        p.atingidos.insert(alvo.clone());
                        self.acertar(w, &a, &p.dono, &alvo, h.ponto, dir);
                        let c = Ctx::de(format!("projetil:{}", d.id))
                            .com_ator(Some(p.dono.clone()))
                            .com_alvo(Some(alvo));
                        self.executar(w, &d.ao_acertar, &c);
                        fim = p.atingidos.len() as u32 > d.atravessa;
                    }
                    None if d.quique > 0.0 => {
                        let n = h.normal.normalize_or(-dir);
                        p.vel = (p.vel - 2.0 * p.vel.dot(n) * n) * d.quique.min(1.0);
                        p.pos += n * 0.01;
                        resta *= d.quique.min(1.0);
                    }
                    None => {
                        self.marcar_cenario(w, &a, &p.dono, &h, dir);
                        p.pos -= dir * 0.02;
                        fim = true;
                    }
                }
            }
            if fim {
                if let Some(x) = &d.explosao {
                    self.explodir(w, p.pos, x, &p.dono, &p.arma);
                }
                self.sumir_projetil(w, &p);
                continue;
            }
            if let Some(id) = &p.entidade
                && let Some(e) = w.entity(id)
            {
                let mut t = e.transform;
                t.translation = p.pos;
                if let Some(dir) = p.vel.try_normalize() {
                    t.rotation = glam::Quat::from_rotation_arc(Vec3::NEG_Z, dir);
                }
                if let Err(err) = w.move_entity(id, t) {
                    self.erro(w, "projetil", format!("'{id}': {err}"));
                }
            }
            self.jog.projeteis.push(p);
        }
    }

    fn sumir_projetil(&mut self, w: &mut World<GameRules>, p: &ProjetilVivo) {
        if let Some(id) = &p.entidade {
            self.remover_entidade(w, id);
        }
    }

    /// Explode: dano e empurrão que caem com a distância, menores atrás de parede, e impulso e
    /// calor nas partículas.
    pub(crate) fn explodir(
        &mut self,
        w: &mut World<GameRules>,
        centro: Vec3,
        x: &ExplosaoDef,
        autor: &str,
        arma: &str,
    ) {
        if !(x.raio > 0.0 && centro.is_finite()) {
            return;
        }
        w.emit(
            WorldEvent::new("combat.explosion", autor, "")
                .with("ponto", centro)
                .with("raio", x.raio),
        );
        if let Some(s) = &x.som {
            self.tocar_som(w, s, autor, Some(centro), 1.0, 1.0);
        }
        for (id, c) in self.feriveis(w) {
            let dist = c.distancia(centro);
            if dist >= x.raio {
                continue;
            }
            let mut forca = 1.0 - dist / x.raio;
            if !self.linha_livre(w, centro, c.centro(), "", &id) {
                forca *= 0.25;
            }
            let dir = (c.centro() - centro + Vec3::Y * 0.3).normalize_or(Vec3::Y);
            self.ferir(
                w,
                &id,
                &Ferimento {
                    quantidade: x.dano * forca,
                    tipo: &x.tipo_dano,
                    autor,
                    arma,
                    ponto: c.mais_perto(centro),
                    empurrao: dir * x.empurrao * forca,
                    critico: false,
                },
            );
        }
        // caixotes e outros corpos rígidos que não têm vida
        for id in w.sobreposicao(centro, x.raio) {
            if self.ferivel(w, &id) {
                continue;
            }
            let (Some(p), Some(v)) = (w.entity_position(&id), w.velocidade(&id)) else {
                continue;
            };
            let forca = (1.0 - p.distance(centro) / x.raio).max(0.0);
            let dir = (p - centro + Vec3::Y * 0.3).normalize_or(Vec3::Y);
            w.definir_velocidade(&id, v + dir * x.empurrao * forca);
        }
        let caixa = Aabb::new(centro - Vec3::splat(x.raio), centro + Vec3::splat(x.raio));
        for i in w.sim.particles_in(&caixa) {
            let k = i as usize;
            let d = w.sim.particles.pos[k] - centro;
            let forca = 1.0 - d.length() / x.raio;
            if forca <= 0.0 {
                continue;
            }
            if x.calor != 0.0 {
                w.sim.particles.temperature[k] += x.calor * forca;
            }
            if w.sim.particles.inv_mass[k] > 0.0 {
                let m = w.sim.particles.mass(i);
                w.sim.wake(i);
                w.sim
                    .apply_impulse(i, d.normalize_or(Vec3::Y) * x.empurrao * forca * m);
            }
        }
    }

    // ---- passo -------------------------------------------------------------------------------

    /// Vida inicial, recarga, botões, golpes, projéteis, regeneração e sumiço dos mortos.
    pub(crate) fn processar_combate(&mut self, w: &mut World<GameRules>) {
        self.jog.lutas.retain(|id, _| w.entities.contains_key(id));
        self.jog.olhares.retain(|id, _| w.entities.contains_key(id));
        if w.game.combatentes.is_empty() && self.jog.projeteis.is_empty() {
            return;
        }
        let agora = w.sim.time;
        let dt = w.sim.config.dt;
        let jogando = self.estado.outcome.jogando();
        let regras: BTreeMap<String, crate::rules::Combatente> = w
            .entities
            .keys()
            .filter_map(|id| self.combatente(w, id).map(|c| (id.clone(), c.clone())))
            .collect();
        for (id, r) in &regras {
            let Some(e) = w.entity_mut(id) else {
                continue;
            };
            e.props
                .entry("vida_max".into())
                .or_insert(Value::Float(r.vida as f64));
            e.props
                .entry("vida".into())
                .or_insert(Value::Float(r.vida as f64));
            if !e.vivo {
                let some = self.jog.lutas.get(id).and_then(|l| l.sumir_em);
                if some.is_some_and(|t| agora + 1e-9 >= t) {
                    self.remover_entidade(w, id);
                }
                continue;
            }
            if r.regenera > 0.0 {
                let quieto = self
                    .jog
                    .lutas
                    .get(id)
                    .and_then(|l| l.ultimo_dano)
                    .is_none_or(|t| agora - t >= r.regenera_apos_s as f64);
                let max = r.vida as f64;
                let vida = e.props.get("vida").and_then(Value::as_f64).unwrap_or(max);
                if quieto && vida < max {
                    let nova = (vida + (r.regenera * dt) as f64).min(max);
                    e.props.insert("vida".into(), Value::Float(nova));
                }
            }
            self.respirar(w, id, r);
            self.embalar_esquiva(w, id);
            self.terminar_recarga(w, id);
            if !jogando {
                continue;
            }
            // botão segurado repete só em arma automática
            let segurado = w.acoes.get(id).and_then(|m| {
                let a = m.get("atacar").filter(|a| a.valor >= 0.5)?;
                let mut p = a.params.clone();
                // a ação só chega quando muda: se já olhou para outro lado, a rajada segue o olhar
                if m.get("olhar").is_some_and(|o| o.passo > a.passo) {
                    p.remove("direcao");
                    p.remove("origem");
                }
                Some(p)
            });
            let pedido = self.luta(id).pedido.take();
            let pedido = match (pedido, segurado) {
                (Some(p), _) => Some(p),
                (None, Some(p)) if self.arma_de(w, id).is_some_and(|a| a.automatica) => {
                    self.pedir_ataque(id, &p);
                    self.luta(id).pedido.take()
                }
                _ => None,
            };
            if let Some(p) = pedido {
                self.atacar(w, id, &p, 0.0);
            }
            self.avancar_golpe(w, id);
        }
        self.deitar_corpos(w);
        self.limpar_corpos(w);
        self.mover_projeteis(w);
    }

    /// O golpe que encontra parede, árvore ou caixote na frente: só avisa, uma vez por golpe. Não marca nem empurra.
    fn golpe_no_cenario(
        &self,
        w: &mut World<GameRules>,
        a: &ArmaDef,
        autor: &str,
        de: Vec3,
        direcao: Vec3,
        alcance: f32,
    ) {
        let hit = self.raio_jogo(w, de, direcao, alcance, 0.0, autor, &BTreeSet::new());
        if let Some(h) = hit.filter(|h| h.entidade.is_none()) {
            w.emit(
                WorldEvent::new("combat.toque", autor, h.corpo.as_deref().unwrap_or(""))
                    .with("arma", a.id.as_str())
                    .with("ponto", h.ponto)
                    .with("normal", h.normal)
                    .with("direcao", direcao)
                    .with("tipo", a.tipo_dano.as_str())
                    .with("material", h.material.as_str()),
            );
        }
    }

    fn avancar_golpe(&mut self, w: &mut World<GameRules>, id: &str) {
        let Some(g) = self.jog.lutas.get(id).and_then(|l| l.golpe.clone()) else {
            return;
        };
        let agora = w.sim.time;
        let antes = agora - w.sim.config.dt as f64;
        let Some(a) = w.game.arma(&g.arma).cloned() else {
            self.luta(id).golpe = None;
            return;
        };
        let ModoArma::CorpoACorpo {
            alcance,
            arco_graus,
            preparo_s,
            janela_s,
        } = a.modo
        else {
            self.luta(id).golpe = None;
            return;
        };
        let abre = g.inicio + preparo_s.max(0.0) as f64;
        let fecha = abre + janela_s.max(0.0) as f64;
        // a janela vale mesmo quando cabe inteira dentro de um passo
        let aberta = agora + 1e-9 >= abre && antes <= fecha + 1e-9;
        if aberta && let Some(eu) = capsula(w, id, self.combatente(w, id)) {
            let frente = Vec3::new(g.direcao.x, 0.0, g.direcao.z).normalize_or(Vec3::X);
            let cos = (arco_graus.clamp(0.0, 360.0) * 0.5).to_radians().cos();
            if antes + 1e-9 < abre {
                self.golpe_no_cenario(w, &a, id, eu.centro(), g.direcao, alcance + eu.raio);
            }
            for (alvo, c) in self.feriveis(w) {
                if alvo == id || g.atingidos.contains(&alvo) {
                    continue;
                }
                let delta = Vec3::new(c.pes.x - eu.pes.x, 0.0, c.pes.z - eu.pes.z);
                let perto = delta.length() - eu.raio - c.raio;
                let altura =
                    c.pes.y <= eu.pes.y + eu.altura + 0.3 && c.pes.y + c.altura >= eu.pes.y - 0.3;
                let colado = delta.length() < 0.2;
                let no_arco = colado || delta.normalize_or(frente).dot(frente) >= cos;
                if perto > alcance || !altura || !no_arco {
                    continue;
                }
                if !self.linha_livre(w, eu.centro(), c.mais_perto(eu.centro()), id, &alvo) {
                    continue;
                }
                if let Some(x) = self.luta(id).golpe.as_mut() {
                    x.atingidos.insert(alvo.clone());
                }
                let dir = delta.normalize_or(frente);
                let ponto = c.mais_perto(eu.centro()) - dir * c.raio;
                self.acertar(w, &a, id, &alvo, ponto, dir);
            }
        }
        if agora >= fecha {
            self.luta(id).golpe = None;
        }
    }
}
