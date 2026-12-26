//! Câmeras sobre o `World`: adaptador [`WorldCameraView`] (implementa [`CameraWorld`]) e a pose
//! da câmera ativa da cena com transição.

use crate::camera::{CameraRig, CameraSwitcher, CameraTarget, CameraWorld};
use crate::pose::{CameraPose, Projection};
use glam::{Quat, Vec3};
use sim_core::{Aabb, BodyId, Dim, ParticleFlags, Phase, RayTarget};
use world::camera::CameraMode;
use world::quadro::{EntidadeQuadro, QuadroMundo, QuadroPar};
use world::scene::{EntityKind, ModeloDef, PersonagemDef};
use world::{SceneGame, World};

/// Altura do peito de um personagem, em alturas dele: o que não chega nela não encurta o braço da câmera.
const PEITO: f32 = 0.72;

/// O mesmo num corpo articulado, em fração da distância do centro de massa aos olhos.
const PEITO_DO_CENTRO: f32 = 0.45;

/// Pose dos olhos de entidades com cabeça (os corpos articulados entram como extensão do mundo).
pub trait HeadPoseSource {
    /// Posição dos olhos e rotação da cabeça da entidade `entity`, se ela tiver cabeça.
    fn head_eye_pose(&self, entity: &str) -> Option<(Vec3, Quat)>;
}

/// Visão do mundo para as câmeras: poses das entidades, olhos e raios contra o cenário.
pub struct WorldCameraView<'a, G: SceneGame = ()> {
    world: &'a World<G>,
    heads: Option<&'a dyn HeadPoseSource>,
    ignorar: BodyId,
    interp: Option<(&'a super::ExtractCache, f32)>,
}

impl<G: SceneGame> std::fmt::Debug for WorldCameraView<'_, G> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorldCameraView")
            .field("heads", &self.heads.is_some())
            .field("ignorar", &self.ignorar)
            .field("alpha", &self.interp.map(|(_, a)| a))
            .finish_non_exhaustive()
    }
}

impl<'a, G: SceneGame> WorldCameraView<'a, G> {
    /// Visão do mundo.
    pub fn new(world: &'a World<G>) -> Self {
        Self {
            world,
            heads: None,
            ignorar: BodyId::NONE,
            interp: None,
        }
    }

    /// As poses das entidades (e dos olhos) seguem as posições interpoladas do quadro (o mesmo
    /// `alpha` da extração; chame [`super::ExtractCache::sync_interpolation`] antes, no quadro).
    pub fn with_interpolation(mut self, cache: &'a super::ExtractCache, alpha: f32) -> Self {
        self.interp = Some((cache, alpha));
        self
    }

    fn deslocamento(&self, id: &str) -> Vec3 {
        match self.interp {
            Some((c, a)) => c.interpolation_offset(self.world, &self.world.entity_particles(id), a),
            None => Vec3::ZERO,
        }
    }

    /// Usa uma fonte de poses de cabeça (corpos articulados).
    pub fn with_heads(mut self, heads: Option<&'a dyn HeadPoseSource>) -> Self {
        self.heads = heads;
        self
    }

    /// Os raios ignoram as partículas do corpo desta entidade (o personagem seguido).
    pub fn ignoring_entity(mut self, id: Option<&str>) -> Self {
        self.ignorar = id
            .and_then(|id| self.world.entity(id))
            .map_or(BodyId::NONE, |e| e.corpo);
        self
    }
}

impl<G: SceneGame> CameraWorld for WorldCameraView<'_, G> {
    fn camera_target(&self, id: &str) -> CameraTarget {
        match self.world.defs.get(id).map(|d| &d.kind) {
            Some(EntityKind::Modelo(m)) => alvo_do_modelo(m),
            Some(EntityKind::Sprite(s)) if s.personagem.is_some() => CameraTarget::Personagem,
            Some(EntityKind::Corpo { .. }) => CameraTarget::Personagem,
            _ => CameraTarget::Outro,
        }
    }

    fn chest_height(&self, id: &str) -> Option<f32> {
        match self.world.defs.get(id).map(|d| &d.kind)? {
            EntityKind::Modelo(m) => m.personagem.as_ref().map(|p| p.altura * PEITO),
            EntityKind::Sprite(s) => s.personagem.as_ref().map(|p| p.altura * PEITO),
            EntityKind::Corpo { .. } => {
                let (olhos, _) = self.heads?.head_eye_pose(id)?;
                Some((olhos.y - self.world.entity_position(id)?.y) * PEITO_DO_CENTRO)
            }
            _ => None,
        }
    }

    /// Centro de massa das partículas da entidade (ou a posição da transformação) e a rotação
    /// da transformação.
    fn entity_pose(&self, id: &str) -> Option<(Vec3, Quat)> {
        let e = self.world.entity(id)?;
        let pos = self.world.entity_position(id)?;
        Some((pos + self.deslocamento(id), e.transform.rotation))
    }

    /// Pela fonte de cabeças; sem ela, no topo das partículas da entidade olhando para a frente
    /// da transformação.
    fn head_eye_pose(&self, id: &str) -> Option<(Vec3, Quat)> {
        // personagem híbrido: a guinada e a arfagem do olhar (yaw 0 = +Z, pitch +90 = baixo)
        if let Some(o) = self.world.olhar_do_personagem(id)
            && let Some(e) = self.world.entity(id)
        {
            let altura = match self.world.defs.get(id).map(|d| &d.kind) {
                Some(EntityKind::Modelo(m)) => m.personagem.as_ref(),
                Some(EntityKind::Sprite(s)) => s.personagem.as_ref(),
                _ => None,
            }
            .map_or(1.8, |p| p.altura);
            let (y, p) = (o.yaw.to_radians(), o.pitch.to_radians());
            let dir = Vec3::new(-y.sin() * p.cos(), -p.sin(), y.cos() * p.cos());
            return Some((
                e.transform.translation + Vec3::Y * altura * 0.9,
                crate::pose::look_rotation(dir, Vec3::Y),
            ));
        }
        if let Some((olho, rot)) = self.heads.and_then(|h| h.head_eye_pose(id)) {
            return Some((olho + self.deslocamento(id), rot));
        }
        let e = self.world.entity(id)?;
        let rot = e.transform.rotation;
        let ps = self.world.entity_particles(id);
        let p = &self.world.sim.particles;
        let topo = ps
            .iter()
            .filter(|&&i| p.is_alive(i))
            .map(|&i| (p.pos[i as usize], p.radius[i as usize]))
            .max_by(|a, b| a.0.y.total_cmp(&b.0.y));
        match topo {
            Some((pos, r)) => {
                let centro = self.world.entity_position(id).unwrap_or(pos);
                let olho = Vec3::new(centro.x, pos.y + r, centro.z) + rot * Vec3::NEG_Z * (r * 2.0);
                Some((olho + self.deslocamento(id), rot))
            }
            None => Some((e.transform.translation + Vec3::Y * 1.7, rot)),
        }
    }

    /// Pelo `Sim::raycast`, atravessando gases e líquidos e o corpo ignorado.
    fn raycast(&self, origin: Vec3, direction: Vec3, max: f32) -> Option<f32> {
        let dir = direction.normalize_or_zero();
        if dir == Vec3::ZERO || max <= 0.0 {
            return None;
        }
        let sim = &self.world.sim;
        let mut andado = 0.0;
        // cada volta sai do outro lado de uma gota: mesmo no fundo de um lago o raio chega à parede
        loop {
            let o = origin + dir * andado;
            let hit = sim.raycast_ignoring(o, dir, max - andado, self.ignorar)?;
            let atravessa = match hit.target {
                RayTarget::Particle(i) => {
                    sim.particles.phase.get(i as usize).copied() != Some(Phase::Solid)
                }
                RayTarget::Collider(_) => false,
            };
            if !atravessa {
                return Some(andado + hit.t);
            }
            let r = match hit.target {
                RayTarget::Particle(i) => sim.particles.radius[i as usize],
                RayTarget::Collider(_) => 0.0,
            };
            andado += hit.t + (2.0 * r).max(1e-3);
            if andado >= max {
                return None;
            }
        }
    }
}

/// Caixa que envolve o mundo (partículas vivas, ou os limites da simulação).
fn caixa_do_mundo<G: SceneGame>(world: &World<G>) -> Aabb {
    let p = &world.sim.particles;
    let mut b = Aabb::EMPTY;
    for i in p.alive() {
        b.grow(p.pos[i as usize]);
    }
    if b.min.x > b.max.x {
        world
            .sim
            .config
            .bounds
            .unwrap_or(Aabb::new(Vec3::splat(-10.0), Vec3::splat(10.0)))
    } else {
        b
    }
}

/// Pose que enquadra o mundo inteiro (quando a cena não tem câmera ativa).
pub fn overview_pose<G: SceneGame>(world: &World<G>) -> CameraPose {
    enquadrar(
        &caixa_do_mundo(world),
        world.sim.config.dim,
        world.sim.config.plane_z,
    )
}

/// Entidade que a câmera segue (os raios dela a atravessam).
fn seguido(m: &CameraMode) -> Option<&str> {
    match m {
        CameraMode::ThirdPerson { target, .. }
        | CameraMode::Side2D { target, .. }
        | CameraMode::Top2D { target, .. } => Some(target.as_str()),
        CameraMode::Head { entity } => Some(entity.as_str()),
        _ => None,
    }
}

fn enquadrar(b: &Aabb, dim: Dim, plano_z: f32) -> CameraPose {
    let c = b.center();
    let raio = (b.size().length() * 0.5).max(2.0);
    if dim == Dim::D2 {
        return CameraPose {
            position: Vec3::new(c.x, c.y, plano_z + 30.0),
            rotation: Quat::IDENTITY,
            projection: Projection::Ortografica {
                meia_altura: (b.size().y * 0.6).max(raio * 0.6),
                near: 0.1,
                far: 100.0,
            },
        };
    }
    let olho = c + Vec3::new(0.55, 0.45, 1.0).normalize() * raio * 1.8;
    CameraPose::look_at(
        olho,
        c,
        Vec3::Y,
        Projection::Perspectiva {
            fov: 55f32.to_radians(),
            near: 0.05,
            far: (raio * 20.0).max(500.0),
        },
    )
}

/// Pose da câmera ativa do mundo (`world.cameras`), com a transição pedida pela cena.
pub fn active_camera_pose<G: SceneGame>(
    world: &World<G>,
    rig: &mut CameraRig,
    switcher: &mut CameraSwitcher,
    dt: f32,
) -> CameraPose {
    active_camera_pose_with(world, rig, switcher, dt, None)
}

/// Como [`active_camera_pose`], com uma fonte de poses de cabeça.
pub fn active_camera_pose_with<G: SceneGame>(
    world: &World<G>,
    rig: &mut CameraRig,
    switcher: &mut CameraSwitcher,
    dt: f32,
    heads: Option<&dyn HeadPoseSource>,
) -> CameraPose {
    let Some(def) = world.active_camera() else {
        return overview_pose(world);
    };
    if switcher.active() != def.id {
        switcher.switch_to(def.id.clone(), world.cameras.transicao);
    }
    let view = WorldCameraView::new(world)
        .with_heads(heads)
        .ignoring_entity(seguido(&def.mode));
    switcher.update_with(rig, |id| world.camera(id), &view, dt)
}

/// Visão de um par de quadros para as câmeras: nada do mundo é tocado, e as poses já saem
/// interpoladas.
pub struct QuadroCameraView<'a> {
    par: &'a QuadroPar,
    alpha: f32,
    ignorar: BodyId,
    /// Entidade seguida: os raios a atravessam.
    seguido: String,
    perto: std::cell::RefCell<Option<Vizinhas>>,
}

impl std::fmt::Debug for QuadroCameraView<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QuadroCameraView")
            .field("passo", &self.par.atual.passo)
            .field("alpha", &self.alpha)
            .finish_non_exhaustive()
    }
}

impl<'a> QuadroCameraView<'a> {
    /// Visão do par com o mesmo `alpha` da extração.
    pub fn new(par: &'a QuadroPar, alpha: f32) -> Self {
        Self {
            par,
            alpha: if par.interpolavel() { alpha } else { 1.0 },
            ignorar: BodyId::NONE,
            seguido: String::new(),
            perto: std::cell::RefCell::new(None),
        }
    }

    /// Os raios ignoram as partículas do corpo desta entidade (o personagem seguido).
    pub fn ignoring_entity(mut self, id: Option<&str>) -> Self {
        self.seguido = id.unwrap_or_default().to_string();
        self.perto = std::cell::RefCell::new(None);
        self.ignorar = id
            .and_then(|id| self.par.atual.entidades.get(id))
            .map_or(BodyId::NONE, |e| e.corpo);
        self
    }

    /// Valor do quadro atual e, com interpolação, o do anterior.
    fn entre(&self, f: impl Fn(&QuadroMundo) -> Option<(Vec3, Quat)>) -> Option<(Vec3, Quat)> {
        let b = f(&self.par.atual)?;
        if self.alpha == 1.0 {
            return Some(b);
        }
        match f(&self.par.anterior) {
            // um salto grande é teleporte
            Some(a) if a.0.distance_squared(b.0) < 25.0 => {
                Some((a.0.lerp(b.0, self.alpha), a.1.slerp(b.1, self.alpha)))
            }
            _ => Some(b),
        }
    }
}

impl CameraWorld for QuadroCameraView<'_> {
    fn camera_target(&self, id: &str) -> CameraTarget {
        let Some(e) = self.par.atual.entidades.get(id) else {
            return CameraTarget::Outro;
        };
        match &e.modelo {
            Some(m) => alvo_do_modelo(m),
            None if e.articulado.is_some() || personagem(e).is_some() => CameraTarget::Personagem,
            None => CameraTarget::Outro,
        }
    }

    fn chest_height(&self, id: &str) -> Option<f32> {
        let q = &self.par.atual;
        if let Some(p) = q.entidades.get(id).and_then(|e| personagem(e)) {
            return Some(p.altura * PEITO);
        }
        let (olhos, _) = q.entidade(id)?.1.olhos?;
        Some((olhos.y - q.posicao(id)?.y) * PEITO_DO_CENTRO)
    }

    fn entity_pose(&self, id: &str) -> Option<(Vec3, Quat)> {
        self.entre(|q| Some((q.posicao(id)?, q.entidade(id)?.1.pose.rotation)))
    }

    /// Os olhos do corpo articulado; sem ele, o topo das partículas ou 1,7 m acima da origem.
    fn head_eye_pose(&self, id: &str) -> Option<(Vec3, Quat)> {
        self.entre(|q| {
            let (_, s) = q.entidade(id)?;
            if let Some((p, r)) = s.olhos {
                // os olhos do quadro olham para +Z; a câmera, para -Z
                return Some((p, r * Quat::from_rotation_y(std::f32::consts::PI)));
            }
            let rot = s.pose.rotation;
            if let Some(p) = q.entidades.get(id).and_then(|e| personagem(e)) {
                return Some((s.pose.translation + Vec3::Y * p.altura * 0.9, rot));
            }
            let p = &q.particulas;
            let topo = q
                .particulas_de(id)
                .iter()
                .map(|&i| (p.pos[i as usize], p.raio[i as usize]))
                .max_by(|a, b| a.0.y.total_cmp(&b.0.y));
            Some(match topo {
                Some((pos, r)) => {
                    let c = q.posicao(id).unwrap_or(pos);
                    (
                        Vec3::new(c.x, pos.y + r, c.z) + rot * Vec3::NEG_Z * (r * 2.0),
                        rot,
                    )
                }
                None => (s.pose.translation + Vec3::Y * 1.7, rot),
            })
        })
    }

    /// Atravessa gases, líquidos e o corpo ignorado.
    fn raycast(&self, origin: Vec3, direction: Vec3, max: f32) -> Option<f32> {
        let dir = direction.normalize_or_zero();
        let q = &*self.par.atual;
        if dir == Vec3::ZERO || max <= 0.0 {
            return None;
        }
        let modelo = super::raio::nos_modelos(q, origin, dir, max, &self.seguido);
        let max = modelo.unwrap_or(max);
        let mut perto = self.perto.borrow_mut();
        // os raios de um quadro saem quase do mesmo ponto: colhe uma vez o que está em volta
        let serve = perto
            .as_ref()
            .is_some_and(|p| p.centro.distance(origin) + max <= p.raio);
        if !serve {
            *perto = Some(Vizinhas::colher(q, origin, max * 1.5 + 2.0, self.ignorar));
        }
        let mut ate = max;
        let mut melhor = modelo;
        for (c, r) in perto.iter().flat_map(|p| &p.esferas) {
            let re = r * sim_core::query::ESPESSURA_RAIO;
            let oc = *c - origin;
            let b = oc.dot(dir);
            let fora2 = oc.length_squared() - b * b;
            if b < -re || b - re > ate || fora2 > re * re {
                continue;
            }
            // de dentro da esfera grossa, o acerto é imediato
            let t = (b - (re * re - fora2).max(0.0).sqrt()).max(0.0);
            if t < ate {
                ate = t;
                melhor = Some(t);
            }
        }
        for c in q.terreno.iter() {
            let passo = if matches!(c.shape, sim_core::Collider::Heightfield(_)) {
                0.5
            } else {
                1.0
            };
            let mut t = 0.0;
            for _ in 0..192 {
                let (d, _) = c.shape.signed_distance(origin + dir * t);
                if d <= 1e-3 {
                    ate = t;
                    melhor = Some(t);
                    break;
                }
                t += (d * passo).max(2e-3);
                if t >= ate {
                    break;
                }
            }
        }
        melhor
    }
}

/// Partículas sólidas em volta de um ponto.
struct Vizinhas {
    centro: Vec3,
    raio: f32,
    esferas: Vec<(Vec3, f32)>,
}

impl Vizinhas {
    fn colher(q: &QuadroMundo, centro: Vec3, raio: f32, ignorar: BodyId) -> Self {
        let p = &q.particulas;
        let fora = ParticleFlags::DEAD.0 | ParticleFlags::NO_COLLIDE.0;
        let esferas = p
            .pos
            .iter()
            .enumerate()
            .filter(|(k, x)| {
                x.distance_squared(centro) <= (raio + 1.0) * (raio + 1.0)
                    && p.fase[*k] == Phase::Solid
                    && p.sinais[*k].0 & fora == 0
                    && !(ignorar.is_some() && p.corpo[*k] == ignorar)
            })
            .map(|(k, x)| (*x, p.raio[k]))
            .collect();
        Self {
            centro,
            raio,
            esferas,
        }
    }
}

fn alvo_do_modelo(m: &ModeloDef) -> CameraTarget {
    if m.veiculo.is_some() {
        CameraTarget::Veiculo
    } else if m.personagem.is_some() {
        CameraTarget::Personagem
    } else {
        CameraTarget::Outro
    }
}

fn personagem(e: &EntidadeQuadro) -> Option<&PersonagemDef> {
    e.modelo
        .as_ref()
        .and_then(|m| m.personagem.as_ref())
        .or_else(|| e.sprite.as_ref().and_then(|s| s.personagem.as_ref()))
}

/// Entidade vista por dentro: a da câmera ativa no modo `Head`.
pub fn entidade_em_primeira_pessoa(q: &QuadroMundo) -> Option<&str> {
    match &q.camera_ativa()?.mode {
        CameraMode::Head { entity } => Some(entity),
        _ => None,
    }
}

/// A câmera ativa segue alguém por fora: só ela se aproxima das coisas sem o jogador querer.
pub fn camera_em_terceira_pessoa(q: &QuadroMundo) -> bool {
    q.camera_ativa()
        .is_some_and(|c| matches!(c.mode, CameraMode::ThirdPerson { .. }))
}

/// Pose que enquadra o mundo inteiro do quadro.
pub fn overview_pose_quadro(q: &QuadroMundo) -> CameraPose {
    let mut b = Aabb::EMPTY;
    for i in q.particulas.vivas() {
        b.grow(q.particulas.pos[i as usize]);
    }
    if b.min.x > b.max.x {
        b = q
            .limites
            .unwrap_or(Aabb::new(Vec3::splat(-10.0), Vec3::splat(10.0)));
    }
    enquadrar(&b, q.dim, q.plano_z)
}

/// Pose da câmera ativa do quadro, com a transição pedida pela cena. `alpha` = o da extração.
pub fn active_camera_pose_quadro(
    par: &QuadroPar,
    alpha: f32,
    rig: &mut CameraRig,
    switcher: &mut CameraSwitcher,
    dt: f32,
) -> CameraPose {
    let q = &*par.atual;
    let Some(def) = q.camera_ativa() else {
        return overview_pose_quadro(q);
    };
    if switcher.active() != def.id {
        switcher.switch_to(def.id.clone(), q.cameras.transicao);
    }
    let view = QuadroCameraView::new(par, alpha).ignoring_entity(seguido(&def.mode));
    switcher.update_with(rig, |id| q.camera(id), &view, dt)
}
