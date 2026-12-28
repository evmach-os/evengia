// Núcleo sobre o Rapier, incluído duas vezes (`d3` e `d2`): `rp` é o crate da dimensão e `conv` as
// conversões dela.

use super::conv::*;
use super::rp;
use super::tipos::*;
use glam::{Mat3, Quat, Vec3};
use rp::control::{CharacterCollision, CharacterLength, KinematicCharacterController};
use rp::geometry::ContactPair;
use rp::math::{Pose, Vector};
use rp::parry::query::ShapeCastOptions;
use rp::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Mutex;

/// Acima desta velocidade um corpo procura contato em todo passo, m/s; abaixo da outra, volta a reaproveitar.
const PROCURA_SEMPRE: (f32, f32) = (0.5, 0.2);

/// Acima desta velocidade, m/s, uma batida pede mais passadas do solver ([`Nucleo::preparar_contatos`]).
const BATIDA_RAPIDA: f32 = 5.0;

/// Passadas do solver por subpasso, sem e com atrito: no comum e com alguém rápido.
const PASSADAS: [(usize, usize); 2] = [(1, 1), (4, 8)];

/// Força por quilo a partir da qual um contato é choque, N/kg: umas três vezes o peso.
const CHOQUE: f32 = 30.0;

/// Maior passo do Rapier; passos maiores são divididos.
const PASSO_MAX: f32 = 1.0 / 60.0;

#[derive(Serialize, Deserialize)]
pub(crate) struct Nucleo {
    mundo: PhysicsWorld,
    corpos: BTreeMap<CorpoId, (RigidBodyHandle, ColliderHandle)>,
    juntas: BTreeMap<JuntaId, ImpulseJointHandle>,
    alvos: BTreeMap<CorpoId, Pose>,
    mexidos: BTreeSet<CorpoId>,
    /// Desligados desde o último passo: ainda têm folha na árvore de consultas.
    saindo: BTreeSet<CorpoId>,
    /// Pediram detecção contínua ([`Nucleo::preparar_contatos`]).
    continuos: BTreeSet<CorpoId>,
    /// Corpos e juntas que saem no começo do próximo passo ([`Nucleo::remover`]).
    a_remover: Vec<RigidBodyHandle>,
    a_soltar: Vec<ImpulseJointHandle>,
    /// Acabou de ser aberto de um snapshot.
    #[serde(skip, default = "sim")]
    aberto: bool,
    pub(crate) plano_z: f32,
}

fn sim() -> bool {
    true
}

impl Clone for Nucleo {
    /// Cópia do que vai no snapshot; os rascunhos do passo recomeçam vazios, como ao abrir um.
    fn clone(&self) -> Self {
        let m = &self.mundo;
        Self {
            mundo: PhysicsWorld {
                gravity: m.gravity,
                integration_parameters: m.integration_parameters,
                islands: m.islands.clone(),
                broad_phase: m.broad_phase.clone(),
                narrow_phase: m.narrow_phase.clone(),
                bodies: m.bodies.clone(),
                colliders: m.colliders.clone(),
                impulse_joints: m.impulse_joints.clone(),
                multibody_joints: m.multibody_joints.clone(),
                soft_bodies: m.soft_bodies.clone(),
                ..PhysicsWorld::default()
            },
            corpos: self.corpos.clone(),
            juntas: self.juntas.clone(),
            alvos: self.alvos.clone(),
            mexidos: self.mexidos.clone(),
            saindo: self.saindo.clone(),
            continuos: self.continuos.clone(),
            a_remover: self.a_remover.clone(),
            a_soltar: self.a_soltar.clone(),
            aberto: self.aberto,
            plano_z: self.plano_z,
        }
    }
}

/// Como dois colisores se encontraram: a normal vai do primeiro para o segundo.
#[derive(Clone, Copy, Default)]
struct Batida {
    ponto: Vec3,
    normal: Vec3,
    velocidade: f32,
    impulso: f32,
}

/// Ponto do contato no mundo. Num colisor de várias peças, ele vem no espaço da peça que encostou.
fn no_mundo(c1: &Collider, m: &ContactManifold, local_p1: Vector) -> Vector {
    let peca = m.subshape_pos1().copied().unwrap_or(Pose::IDENTITY);
    *c1.position() * peca * local_p1
}

/// 1/kg do corpo dono; zero em quem não se move com pancada.
fn massa_inversa(corpos: &RigidBodySet, c: &Collider) -> f32 {
    let b = c.parent().and_then(|h| corpos.get(h));
    b.filter(|b| b.is_dynamic())
        .map_or(0.0, |b| b.mass().recip())
}

#[derive(Default)]
struct Coletor {
    eventos: Mutex<Vec<(CollisionEvent, Option<Batida>)>>,
    choques: Mutex<Vec<Choque>>,
}

impl EventHandler for Coletor {
    fn handle_collision_event(
        &self,
        corpos: &RigidBodySet,
        colisores: &ColliderSet,
        evento: CollisionEvent,
        par: Option<&ContactPair>,
    ) {
        let dados = evento
            .started()
            .then(|| {
                let c1 = colisores.get(evento.collider1())?;
                let c2 = colisores.get(evento.collider2())?;
                let (ponto, normal) = match par.and_then(ContactPair::find_deepest_contact) {
                    Some((m, c)) => (no_mundo(c1, m, c.local_p1), Some(m.data.normal)),
                    None => (c1.translation(), None),
                };
                let vel = |c: &Collider| {
                    c.parent()
                        .and_then(|h| corpos.get(h))
                        .map_or(Vector::ZERO, |b| b.velocity_at_point(ponto))
                };
                let relativa = vel(c1) - vel(c2);
                let v = normal.map_or(relativa.length(), |n| relativa.dot(n).max(0.0));
                let soma = massa_inversa(corpos, c1) + massa_inversa(corpos, c2);
                Some(Batida {
                    ponto: dev(ponto, 0.0),
                    normal: normal.map_or(Vec3::Y, direcao),
                    velocidade: v,
                    impulso: if soma > 0.0 { v / soma } else { 0.0 },
                })
            })
            .flatten();
        if let Ok(mut e) = self.eventos.lock() {
            e.push((evento, dados));
        }
    }

    fn handle_contact_force_event(
        &self,
        _dt: Real,
        corpos: &RigidBodySet,
        colisores: &ColliderSet,
        par: &ContactPair,
        _forca: Real,
    ) {
        let (Some(c1), Some(c2)) = (colisores.get(par.collider1), colisores.get(par.collider2))
        else {
            return;
        };
        let lado = if dono(c1) > dono(c2) { -1.0 } else { 1.0 };
        let (mut pontos, mut maior) = (Vec::new(), (0.0f32, Vec3::Y));
        for m in par.solver_manifolds() {
            let j: f32 = m.points.iter().map(|p| p.data.impulse).sum();
            if j > maior.0 {
                maior = (j, direcao(m.data.normal) * lado);
            }
            for p in m.points.iter().filter(|p| p.data.impulse > 0.0) {
                pontos.push((dev(no_mundo(c1, m, p.local_p1), 0.0), p.data.impulse));
            }
        }
        let impulso: f32 = pontos.iter().map(|p| p.1).sum();
        if impulso > 0.0
            && let Ok(mut v) = self.choques.lock()
        {
            v.push(Choque {
                a: dono(c1).min(dono(c2)),
                b: dono(c1).max(dono(c2)),
                normal: maior.1,
                pontos,
                impulso,
                velocidade: impulso * (massa_inversa(corpos, c1) + massa_inversa(corpos, c2)),
            });
        }
    }

    fn handle_soft_body_tear_event(&self, _s: &SoftBodySet, _e: &SoftBodyTearEvent) {}
}

/// Devolve ao solver os contatos antecipados que o Rapier descarta.
///
/// Entre dois cascos o parry dá até cinco pontos, e a redução para quatro (`manifold_reduction.rs`) só aceita os
/// que estão a menos de 2 cm, sem olhar a antecipação: numa batida sobra um ponto, e o corpo gira em volta dele
/// em vez de parar.
struct Ganchos {
    dt: f32,
    /// Quem passa pela detecção contínua neste passo.
    varridos: HashSet<RigidBodyHandle>,
}

impl PhysicsHooks for Ganchos {
    /// Todo contato vale. Na detecção contínua, só o de quem precisa dela: o Rapier a aplica a todo corpo rápido
    /// quando um único a pede. Ela roda depois do solver, e só então a próxima posição difere da atual.
    fn filter_contact_pair(&self, ctx: &PairFilterContext) -> Option<SolverFlags> {
        let Some(quem) = ctx.rigid_body1 else {
            return Some(SolverFlags::default());
        };
        let b = ctx.bodies.get(quem).filter(|b| b.is_dynamic());
        let varrendo = b.is_some_and(|b| b.next_position() != b.position());
        (!varrendo || self.varridos.contains(&quem)).then(SolverFlags::default)
    }

    fn modify_solver_contacts(&self, ctx: &mut ContactModificationContext) {
        const MAX: usize = 4;
        const NOVO: u32 = 1 << 31;
        let (corpos, colisores) = (ctx.bodies, ctx.colliders);
        let (r1, r2) = (ctx.rigid_body1, ctx.rigid_body2);
        let pose = |h| colisores.get(h).map(|c| *c.position());
        let (Some(pos1), Some(pos2)) = (pose(ctx.collider1), pose(ctx.collider2)) else {
            return;
        };
        let Some(m) = ctx.rigid_mut() else {
            return;
        };
        let pontos = &m.manifold.points;
        let Some(modelo) = m.solver_contacts.first().copied() else {
            return;
        };
        if pontos.len() <= MAX || m.solver_contacts.len() >= MAX {
            return;
        }
        let pos1 = pos1
            * m.manifold
                .subshape_pos1()
                .copied()
                .unwrap_or(Pose::IDENTITY);
        let pos2 = pos2
            * m.manifold
                .subshape_pos2()
                .copied()
                .unwrap_or(Pose::IDENTITY);
        let vel = |h: Option<RigidBodyHandle>, p| {
            h.and_then(|h| corpos.get(h))
                .map_or(Vector::ZERO, |b| b.velocity_at_point(p))
        };
        let normal = *m.normal;
        while m.solver_contacts.len() < MAX {
            // o que chega neste passo e está mais longe dos já escolhidos
            let melhor = pontos
                .iter()
                .enumerate()
                .filter_map(|(i, p)| {
                    let (p1, p2) = (pos1 * p.local_p1, pos2 * p.local_p2);
                    let fecha = (vel(r2, p2) - vel(r1, p1)).dot(normal) * self.dt;
                    if p.dist + fecha > 0.02 {
                        return None;
                    }
                    let longe = m
                        .solver_contacts
                        .iter()
                        .map(|s| (s.anchor1 - p1).length_squared())
                        .fold(f32::INFINITY, f32::min);
                    Some((longe, i, p1, p2))
                })
                .max_by(|a, b| a.0.total_cmp(&b.0));
            let Some((_, i, p1, p2)) = melhor.filter(|x| x.0 > 1e-4) else {
                return;
            };
            let mut novo = modelo;
            novo.anchor1 = p1;
            novo.anchor2 = p2;
            novo.dist = pontos[i].dist;
            novo.contact_id = [i as u32
                | if pontos[i].data.impulse == 0.0 {
                    NOVO
                } else {
                    0
                }];
            m.solver_contacts.push(novo);
        }
    }
}

fn grupos(c: Camadas) -> InteractionGroups {
    InteractionGroups::new(
        Group::from_bits_retain(c.membro),
        Group::from_bits_retain(c.aceita),
        InteractionTestMode::And,
    )
}

fn dono(c: &Collider) -> CorpoId {
    CorpoId(c.user_data as u64)
}

/// Menor medida da caixa da forma, m.
fn menor_lado(s: &SharedShape) -> f32 {
    let l = s.compute_local_aabb().extents();
    direcao(l)
        .to_array()
        .into_iter()
        .filter(|x| *x > 0.0)
        .fold(f32::INFINITY, f32::min)
}

/// Até onde um corpo antecipa o contato num passo: a menor medida dele. Mais que isso, a antecipação esbarra no
/// que o corpo nem tocaria, e a detecção contínua serve melhor.
fn alcance(s: &SharedShape, previsao: f32) -> f32 {
    previsao.max(0.0).min(menor_lado(s))
}

/// A forma pode ser montada.
pub(crate) fn forma_valida(f: &Forma) -> bool {
    forma(f).is_ok()
}

impl Nucleo {
    pub(crate) fn novo(gravidade: Vec3, plano_z: f32) -> Self {
        Self {
            mundo: PhysicsWorld {
                gravity: vet(gravidade),
                ..PhysicsWorld::default()
            },
            corpos: BTreeMap::new(),
            juntas: BTreeMap::new(),
            alvos: BTreeMap::new(),
            mexidos: BTreeSet::new(),
            saindo: BTreeSet::new(),
            continuos: BTreeSet::new(),
            a_remover: Vec::new(),
            a_soltar: Vec::new(),
            aberto: false,
            plano_z,
        }
    }

    fn par(&self, id: CorpoId) -> Resultado<(RigidBodyHandle, ColliderHandle)> {
        self.corpos
            .get(&id)
            .copied()
            .ok_or(ErroRigido::CorpoInexistente(id))
    }

    fn corpo(&self, id: CorpoId) -> Resultado<&RigidBody> {
        let (h, _) = self.par(id)?;
        self.mundo
            .bodies
            .get(h)
            .ok_or(ErroRigido::CorpoInexistente(id))
    }

    fn corpo_mut(&mut self, id: CorpoId) -> Resultado<&mut RigidBody> {
        let (h, _) = self.par(id)?;
        self.mundo
            .bodies
            .get_mut(h)
            .ok_or(ErroRigido::CorpoInexistente(id))
    }

    pub(crate) fn gravidade(&mut self, g: Vec3) {
        self.mundo.gravity = vet(g);
    }

    pub(crate) fn criar(&mut self, id: CorpoId, d: &CorpoDesc) -> Resultado<()> {
        let s = forma(&d.forma)?;
        let previsao = alcance(&s, d.previsao);
        let rb = match d.movimento {
            Movimento::Estatico => RigidBodyBuilder::fixed(),
            Movimento::Dinamico => RigidBodyBuilder::dynamic(),
            Movimento::Cinematico => RigidBodyBuilder::kinematic_position_based(),
        }
        .pose(Pose::from_parts(vet(d.posicao), rot(d.rotacao)))
        .linvel(vet(d.velocidade))
        .angvel(ang(d.angular))
        .linear_damping(d.amortecimento.max(0.0))
        .angular_damping(d.amortecimento_angular.max(0.0))
        .gravity_scale(d.gravidade)
        .ccd_enabled(d.continua)
        .soft_ccd_prediction(previsao);
        let rb = if d.sem_rotacao {
            rb.lock_rotations()
        } else {
            rb
        };
        let tipos = if d.sensor || d.movimento == Movimento::Cinematico {
            ActiveCollisionTypes::all()
        } else {
            ActiveCollisionTypes::default()
        };
        let massa = d.massa.or_else(|| Some(area(&d.forma)? * d.densidade));
        let pesa = massa.unwrap_or_else(|| s.mass_properties(d.densidade.max(1e-3)).mass());
        let mut c = ColliderBuilder::new(s)
            .translation(vet(d.centro))
            .friction(d.atrito.max(0.0))
            .restitution(d.quique.clamp(0.0, 1.0))
            .sensor(d.sensor)
            .collision_groups(grupos(d.camadas))
            .active_collision_types(tipos)
            .user_data(u128::from(id.0));
        c = match massa {
            Some(m) => c.mass(m.max(1e-4)),
            None => c.density(d.densidade.max(1e-3)),
        };
        if d.eventos {
            c = c.active_events(ActiveEvents::COLLISION_EVENTS);
            if d.movimento == Movimento::Dinamico && !d.sensor {
                c = c
                    .active_events(
                        ActiveEvents::COLLISION_EVENTS | ActiveEvents::CONTACT_FORCE_EVENTS,
                    )
                    .contact_force_event_threshold(pesa * CHOQUE);
            }
        }
        let par = self.mundo.insert(rb, c);
        self.corpos.insert(id, par);
        if d.continua {
            self.continuos.insert(id);
        }
        Ok(())
    }

    /// Tira o corpo do mundo. No Rapier ele só sai no começo do próximo passo: o 0.36 avisa as ilhas por uma
    /// lista que não vai no snapshot (`impulse_joint_set.rs`, `island_events`), e salvar entre a remoção e o
    /// passo deixaria nelas junta de corpo que não existe.
    pub(crate) fn remover(&mut self, id: CorpoId) -> bool {
        self.saindo.remove(&id);
        self.continuos.remove(&id);
        self.alvos.remove(&id);
        let Some((h, hc)) = self.corpos.remove(&id) else {
            return false;
        };
        let m = &mut self.mundo;
        if let Some(b) = m.bodies.get_mut(h) {
            b.set_enabled(false);
        }
        if let Some(c) = m.colliders.get_mut(hc) {
            c.set_enabled(false);
        }
        let presas: BTreeSet<_> = m
            .impulse_joints
            .attached_joints(h)
            .map(|(_, _, j, _)| j.into_raw_parts())
            .collect();
        let parceiros: Vec<RigidBodyHandle> = self
            .mundo
            .impulse_joints
            .attached_joints(h)
            .map(|(a, b, ..)| if a == h { b } else { a })
            .collect();
        for p in parceiros {
            self.mundo.wake_up(p, true);
        }
        self.conferir_juntas(h);
        self.juntas
            .retain(|_, j| !presas.contains(&j.into_raw_parts()));
        self.a_remover.push(h);
        true
    }

    /// Escolhe, por corpo, como não perder uma batida no próximo passo de `h` segundos.
    ///
    /// - **Contato sempre procurado.** O Rapier reaproveita o contato de um par até ele andar 2 cm (5 cm, se já se
    ///   toca). Numa batida lenta isso cabe num passo, e os corpos só se veem já um dentro do outro. Colisor com
    ///   gancho não é reaproveitado: quem se move o liga.
    /// - **Detecção contínua.** Ela corta o avanço no primeiro toque, até de um carro que só roça o chão. Onde a
    ///   antecipação alcança, ela resolve melhor; quem anda mais que isso num passo é varrido: contra o que é
    ///   fixo, ou contra tudo se pediu ([`CorpoDesc::continua`]).
    ///
    /// - **Mais passadas do solver.** Com uma só, o primeiro canto a encostar freia quase tudo: a batida reta de um
    ///   corpo rápido vira giro, e o atrito e o quique o lançam. Vale para o mundo inteiro, que é resolvido junto,
    ///   e só nos passos em que alguém anda depressa.
    ///
    /// Devolve os varridos.
    fn preparar_contatos(&mut self, h: f32) -> HashSet<RigidBodyHandle> {
        let m = &mut self.mundo;
        let mut varridos = HashSet::new();
        let mut rapido = false;
        for (id, (rb, hc)) in &self.corpos {
            let Some(b) = m.bodies.get(*rb).filter(|b| b.is_dynamic()) else {
                continue;
            };
            let v = b.linvel().length();
            let anda = !b.is_sleeping();
            rapido |= anda && v > BATIDA_RAPIDA;
            let varre = anda && v * h > b.soft_ccd_prediction();
            if varre {
                varridos.insert(*rb);
            }
            let contra_tudo = varre && self.continuos.contains(id);
            if b.is_ccd_enabled() != contra_tudo
                && let Some(b) = m.bodies.get_mut(*rb)
            {
                b.enable_ccd(contra_tudo);
            }
            let Some(c) = m.colliders.get(*hc) else {
                continue;
            };
            let antes = c.active_hooks();
            let minima = if antes.is_empty() {
                PROCURA_SEMPRE.0
            } else {
                PROCURA_SEMPRE.1
            };
            let quer = if contra_tudo || !anda || v <= minima {
                ActiveHooks::empty()
            } else {
                ActiveHooks::MODIFY_SOLVER_CONTACTS | ActiveHooks::FILTER_CONTACT_PAIRS
            };
            if quer != antes
                && let Some(c) = m.colliders.get_mut(*hc)
            {
                c.set_active_hooks(quer);
            }
        }
        let (sem_atrito, com_atrito) =
            PASSADAS[usize::from(rapido && !crate::batida::sem_passadas())];
        m.integration_parameters.num_internal_pgs_iterations = sem_atrito;
        m.integration_parameters
            .num_internal_stabilization_iterations = com_atrito;
        m.integration_parameters.max_ccd_substeps = usize::from(!varridos.is_empty());
        varridos
    }

    /// O que foi pedido desde o último passo e só agora chega ao Rapier.
    fn descarregar(&mut self) {
        if std::mem::take(&mut self.aberto) {
            // as juntas mexidas antes de salvar: passar por todas refaz os avisos, sem efeito nas outras
            self.mundo.impulse_joints.iter_mut().for_each(drop);
        }
        for j in std::mem::take(&mut self.a_soltar) {
            self.mundo.remove_impulse_joint(j);
        }
        for h in std::mem::take(&mut self.a_remover) {
            self.mundo.remove_body(h);
        }
    }

    pub(crate) fn trocar_forma(&mut self, id: CorpoId, f: &Forma, centro: Vec3) -> Resultado<()> {
        let s = forma(f)?;
        let (_, h) = self.par(id)?;
        let c = self
            .mundo
            .colliders
            .get_mut(h)
            .ok_or(ErroRigido::CorpoInexistente(id))?;
        // de várias peças para uma só, o Rapier 0.36 esquece no solver os contatos das peças que sumiram
        // (`pair_update.rs`: a troca zera o `workspace` que avisaria): a peça única entra como composta
        let s = if c.shape().as_composite_shape().is_some() && s.as_composite_shape().is_none() {
            SharedShape::compound(vec![(Pose::IDENTITY, s)])
        } else {
            s
        };
        let menor = menor_lado(&s);
        c.set_shape(s);
        c.set_translation_wrt_parent(vet(centro));
        let b = self.corpo_mut(id)?;
        if b.soft_ccd_prediction() > menor {
            b.set_soft_ccd_prediction(menor);
        }
        Ok(())
    }

    pub(crate) fn camadas(&mut self, id: CorpoId, camadas: Camadas) -> Resultado<()> {
        let (_, h) = self.par(id)?;
        if let Some(c) = self.mundo.colliders.get_mut(h) {
            c.set_collision_groups(grupos(camadas));
        }
        Ok(())
    }

    pub(crate) fn estado(&self, id: CorpoId) -> Option<EstadoCorpo> {
        let b = self.corpo(id).ok()?;
        let z = self.plano_z;
        Some(EstadoCorpo {
            posicao: dev(b.translation(), z),
            rotacao: dev_rot(b.rotation()),
            velocidade: direcao(b.linvel()),
            angular: dev_ang(velocidade_angular(b)),
            centro_de_massa: dev(b.center_of_mass(), z),
            massa: if b.is_dynamic() { b.mass() } else { 0.0 },
            dormindo: b.is_sleeping(),
        })
    }

    pub(crate) fn velocidade_no_ponto(&self, id: CorpoId, p: Vec3) -> Vec3 {
        self.corpo(id)
            .map_or(Vec3::ZERO, |b| direcao(b.velocity_at_point(vet(p))))
    }

    pub(crate) fn teleportar(&mut self, id: CorpoId, p: Vec3, q: Quat) -> Resultado<()> {
        let pose = Pose::from_parts(vet(p), rot(q));
        self.alvos.remove(&id);
        let b = self.corpo_mut(id)?;
        b.set_position(pose, true);
        if b.is_kinematic() {
            b.set_next_kinematic_position(pose);
        }
        Ok(())
    }

    pub(crate) fn velocidades(&mut self, id: CorpoId, v: Vec3, w: Vec3) -> Resultado<()> {
        let b = self.corpo_mut(id)?;
        b.set_linvel(vet(v), true);
        b.set_angvel(ang(w), true);
        Ok(())
    }

    pub(crate) fn impulso(
        &mut self,
        id: CorpoId,
        i: Vec3,
        ponto: Option<Vec3>,
        acordar: bool,
    ) -> Resultado<()> {
        let b = self.corpo_mut(id)?;
        if b.is_dynamic() {
            match ponto {
                Some(p) => b.apply_impulse_at_point(vet(i), vet(p), acordar),
                None => b.apply_impulse(vet(i), acordar),
            }
        }
        Ok(())
    }

    pub(crate) fn impulso_angular(&mut self, id: CorpoId, i: Vec3) -> Resultado<()> {
        let b = self.corpo_mut(id)?;
        if b.is_dynamic() {
            b.apply_torque_impulse(ang(i), true);
        }
        Ok(())
    }

    /// (M + h·C + h²·K)·Δv = impulso + M·g·h, escrita com a inversa da massa para as travas valerem zero. O peso
    /// entra na conta e o do próximo passo é anulado por uma força, repartida como ele: tirado de uma vez da
    /// velocidade, o corpo subiria um pouco a cada passo e boiaria mais alto quanto maior o passo.
    pub(crate) fn impulso_implicito(
        &mut self,
        id: CorpoId,
        impulso: Vec3,
        torque: Vec3,
        r: &Reacao,
        h: f32,
    ) -> Resultado<()> {
        let gravidade = direcao(self.mundo.gravity);
        let b = self.corpo_mut(id)?;
        if !b.is_dynamic() {
            return Ok(());
        }
        let massa = Mat3::from_diagonal(direcao(b.mass_properties().effective_inv_mass));
        let peso_n = gravidade * (b.gravity_scale() * b.mass());
        let peso = massa * peso_n * h;
        let resolver = |inversa: Mat3, muda: Mat3, direto: Vec3| {
            let m = Mat3::IDENTITY + inversa * muda;
            // um corpo que tomba depressa demais para o passo não tem solução implícita: vai o direto
            if m.determinant() < 1e-3 {
                return direto;
            }
            let v = m.inverse() * direto;
            if v.is_finite() { v } else { direto }
        };
        let vertical = Mat3::from_diagonal(Vec3::Y * r.rigidez.max(0.0));
        let muda = r.amortecimento * h + vertical * (h * h);
        let dv = resolver(massa, muda, massa * impulso + peso);
        let muda = r.amortecimento_giro * h + r.rigidez_giro * (h * h);
        let inercia = inercia_inversa(b);
        let dw = resolver(inercia, muda, inercia * torque);
        let (v, w) = (b.linvel() + vet(dv), velocidade_angular(b) + ang(dw));
        b.set_linvel(v, true);
        b.set_angvel(w, true);
        b.add_force(vet(-peso_n), true);
        Ok(())
    }

    /// Liga ou desliga. `false` = já estava assim.
    pub(crate) fn ativar(&mut self, id: CorpoId, ativo: bool) -> Resultado<bool> {
        let b = self.corpo_mut(id)?;
        let muda = b.is_enabled() != ativo;
        if muda {
            b.set_enabled(ativo);
            if ativo {
                self.saindo.remove(&id);
            } else {
                self.saindo.insert(id);
            }
            let (h, _) = self.par(id)?;
            self.conferir_juntas(h);
        }
        Ok(muda)
    }

    /// Junta só trabalha com as duas pontas ligadas. O Rapier 0.36 a religa quando *uma* delas volta, e o
    /// solver recebe um corpo fora das ilhas (`interaction_groups.rs`: `unreachable!` se a outra é fixa).
    fn conferir_juntas(&mut self, h: RigidBodyHandle) {
        let m = &mut self.mundo;
        let presas: Vec<(ImpulseJointHandle, bool)> = m
            .impulse_joints
            .attached_joints(h)
            .map(|(a, b, j, _)| {
                let ligado = |h| m.bodies.get(h).is_some_and(RigidBody::is_enabled);
                (j, ligado(a) && ligado(b))
            })
            .collect();
        for (j, ligada) in presas {
            if self.a_soltar.contains(&j) {
                continue;
            }
            if let Some(j) = m.impulse_joints.get_mut(j, false) {
                j.data.set_enabled(ligada);
            }
        }
    }

    pub(crate) fn acordar(&mut self, id: CorpoId) {
        if let Ok((h, _)) = self.par(id) {
            self.mundo.wake_up(h, true);
        }
    }

    pub(crate) fn mover_para(&mut self, id: CorpoId, p: Vec3, q: Quat) -> Resultado<()> {
        self.corpo(id)?;
        self.alvos.insert(id, Pose::from_parts(vet(p), rot(q)));
        Ok(())
    }

    /// Quanto o ponto, preso ao corpo, anda no próximo passo.
    pub(crate) fn arrasto(&self, id: CorpoId, p: Vec3, dt: f32) -> Vec3 {
        let Ok(b) = self.corpo(id) else {
            return Vec3::ZERO;
        };
        match self.alvos.get(&id) {
            Some(alvo) => {
                let local = b.position().inverse_transform_point(vet(p));
                direcao(alvo.transform_point(local) - vet(p))
            }
            None if b.is_dynamic() => direcao(b.velocity_at_point(vet(p)) * dt),
            None => Vec3::ZERO,
        }
    }

    pub(crate) fn ligar(&mut self, id: JuntaId, d: &JuntaDesc) -> Resultado<()> {
        let (ha, _) = self.par(d.a)?;
        let (hb, _) = self.par(d.b)?;
        let relativa = self
            .corpo(d.a)?
            .position()
            .inv_mul(self.corpo(d.b)?.position());
        let j = junta(&d.tipo, d.ancora_a, d.ancora_b, relativa, d.colidem);
        let h = self.mundo.insert_impulse_joint(ha, hb, j);
        self.juntas.insert(id, h);
        self.conferir_juntas(ha);
        Ok(())
    }

    pub(crate) fn soltar(&mut self, id: JuntaId) -> bool {
        let Some(h) = self.juntas.remove(&id) else {
            return false;
        };
        if let Some(j) = self.mundo.impulse_joints.get_mut(h, true) {
            j.data.set_enabled(false);
        }
        self.a_soltar.push(h);
        true
    }

    pub(crate) fn passo(
        &mut self,
        dt: f32,
        saida: &mut Vec<EventoRigido>,
        choques: &mut Vec<Choque>,
    ) {
        choques.clear();
        if dt <= 0.0 {
            return;
        }
        let n = (dt / PASSO_MAX - 1e-3).ceil().max(1.0) as u32;
        let coletor = Coletor::default();
        let h = dt / n as f32;
        self.mundo.integration_parameters.dt = dt / n as f32;
        let alvos: Vec<(RigidBodyHandle, Pose, Pose)> = std::mem::take(&mut self.alvos)
            .into_iter()
            .filter_map(|(id, alvo)| {
                let (h, _) = self.corpos.get(&id)?;
                Some((*h, *self.mundo.bodies.get(*h)?.position(), alvo))
            })
            .collect();
        self.saindo.clear();
        self.descarregar();
        for k in 1..=n {
            let ganchos = Ganchos {
                dt: h,
                varridos: self.preparar_contatos(h),
            };
            for (h, de, ate) in &alvos {
                if let Some(b) = self.mundo.bodies.get_mut(*h) {
                    let p = if k == n {
                        *ate
                    } else {
                        de.lerp(ate, k as f32 / n as f32)
                    };
                    b.set_next_kinematic_position(p);
                }
            }
            self.mundo.step_with_events(&ganchos, &coletor);
        }
        // a força que anula o peso ([`Nucleo::impulso_implicito`]) vale um passo só
        for (h, _) in self.corpos.values() {
            let m = &mut self.mundo.bodies;
            if m.get(*h).is_some_and(|b| b.user_force() != Vector::ZERO)
                && let Some(b) = m.get_mut(*h)
            {
                b.reset_forces(false);
            }
        }
        choques.extend(coletor.choques.into_inner().unwrap_or_default());
        // a ordem das partes do passo continua
        choques.sort_by_key(|c| (c.a, c.b));
        for p in choques.iter_mut().flat_map(|c| &mut c.pontos) {
            p.0.z += self.plano_z;
        }
        let brutos = coletor.eventos.into_inner().unwrap_or_default();
        for (e, dados) in brutos {
            self.traduzir(e, dados, saida);
        }
    }

    /// Põe na árvore de consultas os corpos mexidos desde o último passo, sem andar no tempo.
    ///
    /// O `CollisionPipeline` do Rapier não serve para isto: ele consome as marcas de mudança sem avisar as
    /// ilhas, e um corpo novo nunca mais entraria no grupo dos que se movem. Aqui as marcas ficam, e o
    /// próximo passo trata as mudanças como sempre.
    pub(crate) fn sincronizar(&mut self) {
        let m = &mut self.mundo;
        m.bodies
            .propagate_modified_body_positions_to_colliders(&mut m.colliders);
        for id in std::mem::take(&mut self.mexidos) {
            let Some((h, hc)) = self.corpos.get(&id) else {
                continue;
            };
            let (Some(b), Some(c)) = (m.bodies.get(*h), m.colliders.get(*hc)) else {
                continue;
            };
            let caixa = if b.is_enabled() {
                c.shape().compute_aabb(
                    &(*b.position() * c.position_wrt_parent().copied().unwrap_or(Pose::IDENTITY)),
                )
            } else if self.saindo.contains(&id) {
                // sai do alcance das consultas até o passo o tirar da árvore, cada um num canto seu
                let longe = Vector::splat(1e7 + (id.0 % 4096) as f32 * 1e3);
                rp::parry::bounding_volume::Aabb::new(longe, longe)
            } else {
                // já fora da árvore: uma folha nova criaria pares entre desligados, que o Rapier não
                // ligaria a ilha nenhuma quando um deles voltasse
                continue;
            };
            m.broad_phase
                .set_aabb(&m.integration_parameters, *hc, caixa);
        }
    }

    /// O corpo mudou de lugar, forma ou estado: a árvore de consultas precisa saber.
    pub(crate) fn mexeu(&mut self, id: CorpoId) {
        self.mexidos.insert(id);
    }

    fn traduzir(&self, e: CollisionEvent, d: Option<Batida>, saida: &mut Vec<EventoRigido>) {
        let (Some(c1), Some(c2)) = (
            self.mundo.colliders.get(e.collider1()),
            self.mundo.colliders.get(e.collider2()),
        ) else {
            // colisor removido: quem removeu já avisou (ver `MundoRigido::remover`)
            return;
        };
        let (a, b) = (dono(c1), dono(c2));
        if e.sensor() {
            for (s, sensor, outro) in [(c1, a, b), (c2, b, a)] {
                if s.is_sensor() {
                    saida.push(if e.started() {
                        EventoRigido::SensorEntrou { sensor, outro }
                    } else {
                        EventoRigido::SensorSaiu { sensor, outro }
                    });
                }
            }
            return;
        }
        let trocado = a > b;
        let (a, b) = (a.min(b), a.max(b));
        saida.push(if e.started() {
            let mut d = d.unwrap_or_default();
            if self.plano_z != 0.0 {
                d.ponto.z += self.plano_z;
            }
            EventoRigido::ContatoInicio {
                a,
                b,
                ponto: d.ponto,
                normal: if trocado { -d.normal } else { d.normal },
                velocidade: d.velocidade,
                impulso: d.impulso,
            }
        } else {
            EventoRigido::ContatoFim { a, b }
        });
    }

    fn consultar<R>(&self, f: &Filtro, usar: impl FnOnce(QueryPipeline<'_>) -> R) -> R {
        let aceita = |_: ColliderHandle, c: &Collider| {
            c.is_enabled()
                && c.collision_groups().memberships.bits() & f.camadas != 0
                && !f.ignorar.contains(&dono(c))
                && (f.sensores || !c.is_sensor())
        };
        let filtro = QueryFilter::new().predicate(&aceita);
        usar(self.mundo.query_pipeline_with_filter(filtro))
    }

    fn achar(&self, h: ColliderHandle) -> CorpoId {
        self.mundo.colliders.get(h).map(dono).unwrap_or_default()
    }

    pub(crate) fn raio(&self, o: Vec3, d: Vec3, max: f32, f: &Filtro) -> Option<Acerto> {
        let raio = Ray::new(vet(o), vet(d));
        let (h, i) = self.consultar(f, |q| q.cast_ray_and_get_normal(&raio, max, true))?;
        Some(Acerto {
            corpo: self.achar(h),
            distancia: i.time_of_impact,
            ponto: o + d * i.time_of_impact,
            normal: direcao(i.normal),
        })
    }

    pub(crate) fn varredura(
        &self,
        fo: &Forma,
        p: Vec3,
        q: Quat,
        d: Vec3,
        max: f32,
        f: &Filtro,
    ) -> Resultado<Option<Acerto>> {
        let s = forma(fo)?;
        let pose = Pose::from_parts(vet(p), rot(q));
        let o = ShapeCastOptions::with_max_time_of_impact(max);
        let r = self.consultar(f, |c| c.cast_shape(&pose, vet(d), &*s, o));
        Ok(r.map(|(h, i)| Acerto {
            corpo: self.achar(h),
            distancia: i.time_of_impact,
            ponto: dev(i.witness1, self.plano_z),
            normal: direcao(i.normal1),
        }))
    }

    pub(crate) fn sobreposicao(
        &self,
        fo: &Forma,
        p: Vec3,
        q: Quat,
        f: &Filtro,
    ) -> Resultado<Vec<CorpoId>> {
        let s = forma(fo)?;
        let pose = Pose::from_parts(vet(p), rot(q));
        let mut v: Vec<CorpoId> = self.consultar(f, |c| {
            c.intersect_shape(pose, &*s).map(|(_, c)| dono(c)).collect()
        });
        v.sort_unstable();
        v.dedup();
        Ok(v)
    }

    pub(crate) fn tocaria(&self, id: CorpoId, p: Vec3, q: Quat, f: &Filtro) -> Vec<CorpoId> {
        let Some(c) = (self.par(id).ok()).and_then(|(_, h)| self.mundo.colliders.get(h)) else {
            return Vec::new();
        };
        let corpo = Pose::from_parts(vet(p), rot(q));
        let pose = corpo * c.position_wrt_parent().copied().unwrap_or(Pose::IDENTITY);
        let mut v: Vec<CorpoId> = self.consultar(f, |x| {
            (x.intersect_shape(pose, c.shape()).map(|(_, c)| dono(c)))
                .filter(|c| *c != id)
                .collect()
        });
        v.sort_unstable();
        v.dedup();
        v
    }

    /// Distância com sinal do ponto à superfície do corpo (negativa = dentro) e normal para fora.
    pub(crate) fn distancia(&self, id: CorpoId, p: Vec3) -> Option<(f32, Vec3)> {
        let (_, h) = self.par(id).ok()?;
        let c = self.mundo.colliders.get(h)?;
        let q = vet(p);
        let proj = c.shape().project_point(c.position(), q, false);
        let d = q - proj.point;
        let l = d.length();
        if l < 1e-6 {
            let fora = direcao(q - c.compute_aabb().center()).normalize_or(Vec3::Y);
            return Some((0.0, fora));
        }
        let n = direcao(d / l);
        Some(if proj.is_inside { (-l, -n) } else { (l, n) })
    }

    pub(crate) fn limites(&self, id: CorpoId) -> Option<(Vec3, Vec3)> {
        let (_, h) = self.par(id).ok()?;
        let a = self.mundo.colliders.get(h)?.compute_aabb();
        Some((dev(a.mins, self.plano_z), dev(a.maxs, self.plano_z)))
    }

    /// Volume do colisor, m³ (em 2D, com 1 m de espessura).
    pub(crate) fn volume(&self, id: CorpoId) -> f32 {
        self.par(id)
            .ok()
            .and_then(|(_, h)| self.mundo.colliders.get(h))
            .map_or(0.0, |c| c.volume())
    }

    pub(crate) fn deslizar(
        &mut self,
        id: CorpoId,
        desejado: Vec3,
        d: &Deslize,
        dt: f32,
    ) -> Resultado<ResultadoDeslize> {
        let (h, hc) = self.par(id)?;
        let z = self.plano_z;
        let plano = d.apoio.and_then(|a| self.corpos.get(&a)).map(|c| c.0);
        let m = &mut self.mundo;
        let c = m
            .colliders
            .get(hc)
            .ok_or(ErroRigido::CorpoInexistente(id))?;
        let (s, meu) = (c.shared_shape().clone(), c.collision_groups());
        let pose =
            *m.bodies[h].position() * c.position_wrt_parent().copied().unwrap_or(Pose::IDENTITY);
        // removido neste passo: ainda tem folha na árvore
        let ligado = |_: ColliderHandle, c: &Collider| c.is_enabled();
        let filtro = QueryFilter::new()
            .exclude_sensors()
            .exclude_rigid_body(h)
            .groups(meu)
            .predicate(&ligado);
        let inicio = dev(pose.translation, 0.0);
        let r = {
            let consulta = |f| {
                m.broad_phase.as_query_pipeline(
                    m.narrow_phase.query_dispatcher(),
                    &m.bodies,
                    &m.colliders,
                    f,
                )
            };
            Passeio {
                q: consulta(filtro),
                forma: &*s,
                rotacao: pose.rotation,
                d,
                piso_min: d.rampa_max.cos() - 1e-4,
            }
            .andar(inicio, desejado, plano)
        };
        if d.massa > 0.0 && !r.toques.is_empty() {
            let controle = KinematicCharacterController {
                offset: CharacterLength::Absolute(d.folga.max(1e-3)),
                ..KinematicCharacterController::default()
            };
            let mut q = m.broad_phase.as_query_pipeline_mut(
                m.narrow_phase.query_dispatcher(),
                &mut m.bodies,
                &mut m.colliders,
                filtro,
            );
            controle.solve_character_collision_impulses(dt, &mut q, &*s, d.massa, &r.toques);
        }
        let colisores = &self.mundo.colliders;
        let toques = r
            .toques
            .iter()
            .map(|t| Acerto {
                corpo: colisores.get(t.handle).map(dono).unwrap_or_default(),
                distancia: t.translation_applied.length(),
                ponto: dev(t.hit.witness1, z),
                normal: direcao(t.hit.normal1),
            })
            .collect();
        let deslocamento = r.fim - inicio;
        let b = self.corpo(id)?;
        let mut alvo = *b.position();
        alvo.translation += vet(deslocamento);
        self.alvos.insert(id, alvo);
        Ok(ResultadoDeslize {
            deslocamento,
            no_chao: r.piso.is_some(),
            escorregando: r.escorregando,
            apoio: r.piso.map(|(h, _)| self.achar(h)),
            normal: r.piso.map_or(Vec3::Y, |(_, n)| n),
            toques,
        })
    }

    /// Pares em contato de um corpo: o outro corpo e se é sensor.
    pub(crate) fn contatos(&self, id: CorpoId) -> Vec<CorpoId> {
        let Ok((_, h)) = self.par(id) else {
            return Vec::new();
        };
        let mut v: Vec<CorpoId> = self
            .mundo
            .contact_pairs_with(h)
            .filter(|p| p.has_any_active_contact())
            .map(|p| {
                self.achar(if p.collider1 == h {
                    p.collider2
                } else {
                    p.collider1
                })
            })
            .collect();
        v.sort_unstable();
        v.dedup();
        v
    }

    pub(crate) fn contatos_com_forca(&self) -> Vec<Contato> {
        let m = &self.mundo;
        let mut v: Vec<Contato> = m
            .contact_pairs()
            .filter_map(|p| {
                let impulso = p.total_impulse_magnitude();
                if impulso <= 0.0 {
                    return None;
                }
                let (c1, c2) = (m.colliders.get(p.collider1)?, m.colliders.get(p.collider2)?);
                let (man, c) = p.find_deepest_contact()?;
                let ponto = no_mundo(c1, man, c.local_p1);
                let vel = |c: &Collider| {
                    c.parent()
                        .and_then(|h| m.bodies.get(h))
                        .map_or(Vec3::ZERO, |b| direcao(b.velocity_at_point(ponto)))
                };
                let (mut normal, mut rel) = (direcao(man.data.normal), vel(c1) - vel(c2));
                let (a, b) = (dono(c1), dono(c2));
                if a > b {
                    (normal, rel) = (-normal, -rel);
                }
                Some(Contato {
                    a: a.min(b),
                    b: a.max(b),
                    ponto: dev(ponto, self.plano_z),
                    normal,
                    deslize: rel - normal * rel.dot(normal),
                    impulso,
                })
            })
            .collect();
        v.sort_by_key(|c| (c.a, c.b));
        v
    }

    /// Sensores que o corpo ocupa e corpos dentro dele, se for sensor.
    pub(crate) fn sensores(&self, id: CorpoId) -> Vec<(CorpoId, CorpoId)> {
        let Ok((_, h)) = self.par(id) else {
            return Vec::new();
        };
        let mut v = Vec::new();
        for (a, _, b, _, dentro) in self.mundo.intersection_pairs_with(h) {
            if !dentro {
                continue;
            }
            for (s, o) in [(a, b), (b, a)] {
                if self.mundo.colliders.get(s).is_some_and(Collider::is_sensor) {
                    v.push((self.achar(s), self.achar(o)));
                }
            }
        }
        v.sort_unstable();
        v.dedup();
        v
    }
}

/// Movimento de um personagem num passo: desliza pelas superfícies, sobe degraus e gruda no chão.
///
/// O controlador do Rapier 0.36 não serve: conta como chão qualquer superfície com menos de 89,9° e, em 2D,
/// mede a inclinação com sinal, então parede e degrau só existem para um dos lados. As varreduras, as mesmas
/// para 2D e 3D, são em `Vec3` (em 2D, Z = 0).
struct Passeio<'a> {
    q: QueryPipeline<'a>,
    forma: &'a dyn Shape,
    rotacao: rp::math::Rotation,
    d: &'a Deslize,
    /// Menor Y da normal em que se pisa.
    piso_min: f32,
}

struct Passeado {
    fim: Vec3,
    piso: Option<(ColliderHandle, Vec3)>,
    escorregando: bool,
    toques: Vec<CharacterCollision>,
}

/// Toque de uma varredura.
struct Toque {
    handle: ColliderHandle,
    t: f32,
    normal: Vec3,
    ponto: Vec3,
    hit: rp::parry::query::ShapeCastHit,
}

fn no_plano(v: Vec3) -> Vec3 {
    Vec3::new(v.x, 0.0, v.z)
}

impl Passeio<'_> {
    fn pose(&self, p: Vec3) -> Pose {
        Pose::from_parts(vet(p), self.rotacao)
    }

    /// Varre a forma e devolve a primeira superfície de encontro à qual ela vai.
    fn varrer(&self, p: Vec3, dir: Vec3, max: f32) -> Option<Toque> {
        let o = ShapeCastOptions {
            target_distance: self.d.folga.max(1e-3),
            stop_at_penetration: false,
            max_time_of_impact: max,
            compute_impact_geometry_on_penetration: true,
        };
        let (handle, hit) = self.q.cast_shape(&self.pose(p), vet(dir), self.forma, o)?;
        Some(Toque {
            handle,
            t: hit.time_of_impact,
            normal: direcao(hit.normal1),
            ponto: dev(hit.witness1, 0.0),
            hit,
        })
    }

    /// Superfície embaixo, até `alcance`; `t` pode ser um pouco negativo. Começa um fio acima: partindo da
    /// própria distância de contato, a varredura às vezes não acha o chão em que já se está.
    fn embaixo(&self, p: Vec3, alcance: f32) -> Option<Toque> {
        const FIO: f32 = 0.01;
        let mut t = self.varrer(p + Vec3::Y * FIO, -Vec3::Y, alcance + FIO)?;
        t.t -= FIO;
        Some(t)
    }

    /// Chão pisável logo abaixo do centro. Encostada na base de uma rampa íngreme, a forma toca a rampa e o
    /// chão ao mesmo tempo, e a varredura pode devolver a rampa.
    fn sob_o_centro(&self, p: Vec3) -> Option<(ColliderHandle, Vec3)> {
        let fundo = -self.forma.compute_local_aabb().mins.y;
        let raio = Ray::new(vet(p), vet(-Vec3::Y));
        let (h, i) = self.q.cast_ray_and_get_normal(&raio, fundo + 0.05, false)?;
        let n = direcao(i.normal);
        (n.y >= self.piso_min).then_some((h, n))
    }

    /// Dá para pisar neste toque. Na quina de um degrau a normal da cápsula é inclinada, mas quem sustenta
    /// é o topo dele: vale a normal logo para dentro da quina.
    fn pisavel(&self, t: &Toque) -> bool {
        if t.normal.y >= self.piso_min {
            return true;
        }
        if t.normal.y <= 1e-3 {
            return false;
        }
        let dentro = no_plano(t.normal).normalize_or_zero();
        let o = t.ponto - dentro * 0.02 + Vec3::Y * 0.05;
        self.q
            .cast_ray_and_get_normal(&Ray::new(vet(o), vet(-Vec3::Y)), 0.1, false)
            .is_some_and(|(_, i)| direcao(i.normal).y >= self.piso_min)
    }

    /// Tira a forma de dentro do que a invadiu (porta, plataforma, objeto empurrado).
    fn desencostar(&self, mut p: Vec3) -> Vec3 {
        let folga = self.d.folga.max(1e-3);
        for _ in 0..4 {
            let pose = self.pose(p);
            let caixa = self.forma.compute_aabb(&pose).loosened(folga);
            let mut pior: Option<(f32, Vec3)> = None;
            for (_, c) in self.q.intersect_aabb_conservative(caixa) {
                // o obstáculo vai em primeiro: com o semiespaço em segundo, o parry 0.31.1 esquece de
                // inverter a pose relativa e vê penetração em qualquer plano, por mais longe que esteja
                if let Ok(Some(k)) =
                    rp::parry::query::contact(c.position(), c.shape(), &pose, self.forma, 0.0)
                    && k.dist < -1e-4
                    && pior.is_none_or(|(d, _)| k.dist < d)
                {
                    pior = Some((k.dist, direcao(k.normal1)));
                }
            }
            let Some((dist, n)) = pior else {
                break;
            };
            p += n * (folga - dist).min(0.5);
        }
        p
    }

    /// Anda deslizando. `no_chao`: paredes não levantam nem abaixam quem anda, e uma rampa pisável não tira
    /// velocidade horizontal.
    fn deslizar(
        &self,
        mut p: Vec3,
        mov: Vec3,
        no_chao: bool,
        toques: &mut Vec<CharacterCollision>,
    ) -> Vec3 {
        let inicio = p;
        let mut resta = mov;
        let mut parede: Option<Vec3> = None;
        for _ in 0..8 {
            let l = resta.length();
            if l < 1e-5 {
                break;
            }
            let dir = resta / l;
            let Some(t) = self.varrer(p, dir, l) else {
                p += resta;
                break;
            };
            p += dir * t.t;
            resta -= dir * t.t;
            toques.push(CharacterCollision {
                handle: t.handle,
                character_pos: self.pose(p),
                translation_applied: vet(p - inicio),
                translation_remaining: vet(resta),
                hit: t.hit,
            });
            let n = t.normal;
            if n.y >= self.piso_min {
                let h = no_plano(resta);
                resta = h - Vec3::Y * (h.dot(n) / n.y);
            } else {
                let reto = resta - n * resta.dot(n).min(0.0);
                let deitada = no_plano(n).normalize_or_zero();
                // andar contra uma rampa íngreme ou um teto inclinado é andar contra uma parede
                let n = if deitada != Vec3::ZERO && (no_chao || reto.y > resta.y.max(0.0)) {
                    deitada
                } else {
                    n
                };
                resta -= n * resta.dot(n).min(0.0);
                if let Some(outra) = parede
                    && resta.dot(outra) < 0.0
                {
                    // canto: só sobra o caminho ao longo das duas
                    let quina = outra.cross(n).normalize_or_zero();
                    resta = quina * resta.dot(quina);
                }
                parede = Some(n);
            }
            // um fio para longe da superfície, para a próxima varredura não começar presa nela
            p += t.normal * 1e-4;
        }
        p
    }

    /// Sobe um degrau: levanta, avança e desce sobre ele. `None` = não há degrau pisável à frente.
    fn subir(&self, de: Vec3, h: Vec3, ate: Vec3) -> Option<Vec3> {
        let livre = self
            .varrer(de, Vec3::Y, self.d.degrau)
            .map_or(self.d.degrau, |t| t.t);
        if livre < 1e-3 {
            return None;
        }
        let alto = self.deslizar(de + Vec3::Y * livre, h, true, &mut Vec::new());
        let t = self.varrer(alto, -Vec3::Y, livre + self.d.colar)?;
        let dinamico = self
            .q
            .colliders
            .get(t.handle)
            .and_then(|c| self.q.bodies.get(c.parent()?))
            .is_some_and(RigidBody::is_dynamic);
        let fim = alto - Vec3::Y * t.t;
        let avanco = |p: Vec3| no_plano(p - de).dot(h.normalize_or_zero());
        (!dinamico && self.pisavel(&t) && avanco(fim) > avanco(ate) + 1e-3).then_some(fim)
    }

    fn andar(&self, inicio: Vec3, mov: Vec3, apoio: Option<RigidBodyHandle>) -> Passeado {
        let d = self.d;
        let de = self.desencostar(inicio);
        let mut toques = Vec::new();
        let no_chao = d.colar > 0.0;
        let mut p = self.deslizar(de, mov, no_chao, &mut toques);
        let h = no_plano(mov);
        let falta = h.length() - no_plano(p - de).dot(h.normalize_or_zero());
        if no_chao
            && d.degrau > 0.0
            && falta > 1e-3
            && let Some(q) = self.subir(de, h, p)
        {
            p = q;
            // subiu: o espelho do degrau não freia nem é empurrado
            toques.clear();
        }
        // chão: gruda em quem já pisava; quem cai só precisa encostar
        let mut piso = None;
        let mut escorregando = false;
        if mov.y <= 1e-6 {
            let alcance = if no_chao { d.colar } else { 0.01 };
            if let Some(t) = self.embaixo(p, alcance) {
                if self.pisavel(&t) {
                    p -= Vec3::Y * t.t;
                    piso = Some((t.handle, t.normal));
                } else if let Some(x) = self.sob_o_centro(p) {
                    piso = Some(x);
                } else {
                    escorregando = true;
                }
            }
        }
        // o chão que se move leva junto; ele ainda está no lugar antigo, então não conta como obstáculo
        let l = d.arrasto.length();
        if l > 1e-6 {
            let dir = d.arrasto / l;
            let mut q = self.q;
            q.filter.predicate = None;
            let livre = |h: ColliderHandle, c: &Collider| {
                self.q.filter.test(self.q.bodies, h, c) && (apoio.is_none() || c.parent() != apoio)
            };
            q.filter.predicate = Some(&livre);
            let sem_apoio = Passeio { q, ..*self };
            p += dir * sem_apoio.varrer(p, dir, l).map_or(l, |t| t.t);
        }
        Passeado {
            fim: p,
            piso,
            escorregando,
            toques,
        }
    }
}
