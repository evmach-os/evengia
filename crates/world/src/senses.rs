//! Sentidos para os agentes: visão de baixa resolução por raios na CPU, audição a partir dos
//! eventos do mundo e a percepção pronta para o adaptador do ModBridge.
//!
//! - **Visão** ([`vision_from`], [`entity_vision`]): uma imagem pequena (ex. 32×24) lançada da
//!   cabeça (pose dos olhos do corpo, [`crate::ext::corpos::head_eye_pose`]) com
//!   `Sim::raycast_ignoring`: profundidade, material e temperatura por pixel. A câmera olha
//!   para `rotação * +Z` com `rotação * +Y` para cima (convenção do `bodies`); o pixel (0, 0) é
//!   o canto superior esquerdo. Por padrão o olhar é estabilizado (segue a direção horizontal
//!   da cabeça; [`VisionConfig::estabilizar`]). Determinística: só depende do estado.
//! - **Audição** ([`hear`], [`entity_hearing`]): sons dos eventos do passo — impactos
//!   (pelo impulso), quebras, respingos, ignições, passos (`body.step`), quedas, falas
//!   (`dialog.line`), chuva — com nível na fonte em dB a 1 m, atenuação esférica
//!   (−20 log₁₀ d), perda por oclusão (raio do ouvinte à fonte bloqueado) e limiar.
//! - **Percepção** ([`perceive`]): entidades vistas (distância, azimute, elevação, linha de
//!   visada), sons e, se pedido, a imagem de visão.

use crate::ext::corpos::head_eye_pose;
use crate::scene::SceneGame;
use crate::value::Value;
use crate::world::{World, WorldEvent};
use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};
use sim_core::{BodyId, MaterialId, RayTarget, SimEvent};

/// Configuração da visão.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VisionConfig {
    /// Largura da imagem, pixels.
    pub largura: u32,
    /// Altura da imagem, pixels.
    pub altura: u32,
    /// Campo de visão horizontal, graus.
    pub fov_graus: f32,
    /// Alcance, m.
    pub alcance: f32,
    /// Olhar estabilizado (como o reflexo vestíbulo-ocular): os olhos seguem a direção
    /// horizontal da cabeça, sem a inclinação e o giro lateral dela, olhando
    /// [`VisionConfig::olhar_abaixo_graus`] para baixo. Desligado = exatamente a rotação do
    /// osso da cabeça.
    pub estabilizar: bool,
    /// Quanto o olhar estabilizado aponta para baixo do horizonte, graus.
    pub olhar_abaixo_graus: f32,
}

impl Default for VisionConfig {
    fn default() -> Self {
        Self {
            largura: 32,
            altura: 24,
            fov_graus: 90.0,
            alcance: 30.0,
            estabilizar: true,
            olhar_abaixo_graus: 10.0,
        }
    }
}

impl VisionConfig {
    /// Rotação do olhar a partir da rotação da cabeça (ver [`VisionConfig::estabilizar`]).
    pub fn gaze(&self, cabeca: Quat) -> Quat {
        if !self.estabilizar {
            return cabeca;
        }
        let f = cabeca * Vec3::Z;
        let giro = if f.x * f.x + f.z * f.z > 1e-8 {
            f.x.atan2(f.z)
        } else {
            0.0
        };
        Quat::from_rotation_y(giro) * Quat::from_rotation_x(self.olhar_abaixo_graus.to_radians())
    }
}

/// Imagem de visão (linha a linha, de cima para baixo).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VisionImage {
    /// Largura, pixels.
    pub largura: u32,
    /// Altura, pixels.
    pub altura: u32,
    /// Origem dos raios (olhos).
    pub origem: Vec3,
    /// Rotação da cabeça.
    pub rotacao: Quat,
    /// Alcance usado, m.
    pub alcance: f32,
    /// Distância até o que o raio acertou (alcance = nada), m.
    pub profundidade: Vec<f32>,
    /// Material acertado (`None` = nada).
    pub material: Vec<Option<MaterialId>>,
    /// Temperatura do que foi acertado (ar no fim do raio quando não acertou nada), °C.
    pub temperatura: Vec<f32>,
    /// Corpo acertado (`BodyId::NONE` = colisor, material solto ou nada).
    pub corpo: Vec<BodyId>,
}

impl VisionImage {
    /// Índice do pixel (x, y).
    pub fn index(&self, x: u32, y: u32) -> usize {
        (y * self.largura + x) as usize
    }

    /// Pixels que acertaram algo.
    pub fn hits(&self) -> usize {
        self.material.iter().filter(|m| m.is_some()).count()
    }

    /// Profundidade em ASCII (perto = denso, longe = claro, nada = espaço), uma linha por
    /// linha da imagem.
    pub fn to_ascii(&self) -> String {
        const TONS: &[u8] = b"@%#*+=-:. ";
        let mut s = String::with_capacity(((self.largura + 1) * self.altura) as usize);
        for y in 0..self.altura {
            for x in 0..self.largura {
                let i = self.index(x, y);
                let c = if self.material[i].is_none() {
                    ' '
                } else {
                    let t = (self.profundidade[i] / self.alcance.max(1e-3)).clamp(0.0, 1.0);
                    TONS[((t * (TONS.len() - 2) as f32).round() as usize).min(TONS.len() - 2)]
                        as char
                };
                s.push(c);
            }
            s.push('\n');
        }
        s
    }

    /// Materiais em ASCII: a inicial do nome de cada material (nada = espaço).
    pub fn to_ascii_materials(&self, reg: &materials::MaterialRegistry) -> String {
        let mut s = String::new();
        for y in 0..self.altura {
            for x in 0..self.largura {
                let c = match self.material[self.index(x, y)] {
                    Some(m) => reg.name(m).chars().next().unwrap_or('?'),
                    None => ' ',
                };
                s.push(c);
            }
            s.push('\n');
        }
        s
    }

    /// Vetor de observação normalizado: profundidade ÷ alcance, depois temperatura
    /// ((°C − 20) ÷ 50), por pixel.
    pub fn to_vec(&self) -> Vec<f32> {
        let mut v = Vec::with_capacity(self.profundidade.len() * 2);
        v.extend(
            self.profundidade
                .iter()
                .map(|d| (d / self.alcance.max(1e-3)).clamp(0.0, 1.0)),
        );
        v.extend(self.temperatura.iter().map(|t| {
            if t.is_finite() {
                (t - 20.0) / 50.0
            } else {
                0.0
            }
        }));
        v
    }
}

/// Direção do raio do pixel (x, y) no espaço da cabeça (+Z frente, +Y cima, +X esquerda).
fn pixel_dir(cfg: &VisionConfig, x: u32, y: u32) -> Vec3 {
    let w = cfg.largura.max(1) as f32;
    let h = cfg.altura.max(1) as f32;
    let th = (cfg.fov_graus.clamp(1.0, 179.0).to_radians() * 0.5).tan();
    let tv = th * h / w;
    let u = ((x as f32 + 0.5) / w * 2.0 - 1.0) * th;
    let v = (1.0 - (y as f32 + 0.5) / h * 2.0) * tv;
    Vec3::new(-u, v, 1.0).normalize()
}

/// Imagem de visão a partir de uma pose (olhos em `origem`, cabeça em `rotacao`), ignorando
/// as partículas do corpo `ignorar`.
pub fn vision_from<G: SceneGame>(
    world: &World<G>,
    origem: Vec3,
    rotacao: Quat,
    ignorar: BodyId,
    cfg: &VisionConfig,
) -> VisionImage {
    let n = (cfg.largura * cfg.altura) as usize;
    let mut img = VisionImage {
        largura: cfg.largura,
        altura: cfg.altura,
        origem,
        rotacao,
        alcance: cfg.alcance,
        profundidade: vec![cfg.alcance; n],
        material: vec![None; n],
        temperatura: vec![f32::NAN; n],
        corpo: vec![BodyId::NONE; n],
    };
    let sim = &world.sim;
    for y in 0..cfg.altura {
        for x in 0..cfg.largura {
            let i = (y * cfg.largura + x) as usize;
            let dir = rotacao * pixel_dir(cfg, x, y);
            match sim.raycast_ignoring(origem, dir, cfg.alcance, ignorar) {
                Some(h) => {
                    img.profundidade[i] = h.t;
                    match h.target {
                        RayTarget::Particle(j) => {
                            let k = j as usize;
                            img.material[i] = Some(sim.particles.material[k]);
                            img.temperatura[i] = sim.particles.temperature[k];
                            img.corpo[i] = sim.particles.body[k];
                        }
                        RayTarget::Collider(c) => {
                            img.material[i] = Some(sim.colliders[c].material);
                            img.temperatura[i] = world.climate.sample(h.point).temperatura;
                        }
                    }
                }
                None => {
                    img.temperatura[i] =
                        world.climate.sample(origem + dir * cfg.alcance).temperatura;
                }
            }
        }
    }
    img
}

/// Imagem de visão a partir da cabeça de uma entidade (com corpo: olhos do osso da cabeça;
/// sem corpo: posição e rotação da entidade).
pub fn entity_vision<G: SceneGame>(
    world: &World<G>,
    entidade: &str,
    cfg: &VisionConfig,
) -> Option<VisionImage> {
    let (p, q) = head_eye_pose(world, entidade)?;
    let corpo = world.entity(entidade).map_or(BodyId::NONE, |e| e.corpo);
    Some(vision_from(world, p, cfg.gaze(q), corpo, cfg))
}

// ---------------------------------------------------------------------------------------------
// Obstrução
// ---------------------------------------------------------------------------------------------

/// Fração (0..1) de 5 raios paralelos (o central e 4 deslocados `espessura` para os lados)
/// que batem em algo antes de chegar a `alvo`, ignorando o corpo `ignorar` e não contando o
/// próprio corpo do alvo (`corpo_alvo`). Um raio só passaria pelas frestas entre as partículas
/// de uma parede; o feixe não.
pub fn obstruction<G: SceneGame>(
    world: &World<G>,
    de: Vec3,
    alvo: Vec3,
    ignorar: BodyId,
    corpo_alvo: BodyId,
    espessura: f32,
) -> f32 {
    let delta = alvo - de;
    let d = delta.length();
    if d < 1e-4 {
        return 0.0;
    }
    let dir = delta / d;
    let u = dir.cross(Vec3::Y).normalize_or(Vec3::X);
    let v = dir.cross(u).normalize_or(Vec3::Z);
    let mut bloqueados = 0;
    for off in [Vec3::ZERO, u, -u, v, -v] {
        let o = de + off * espessura;
        let alcance = (d - 0.05).max(0.0);
        let bate = match world.sim.raycast_ignoring(o, dir, alcance, ignorar) {
            None => false,
            Some(h) => match h.target {
                RayTarget::Particle(j) => {
                    !(corpo_alvo.is_some() && world.sim.particles.body[j as usize] == corpo_alvo)
                }
                RayTarget::Collider(_) => true,
            },
        };
        if bate {
            bloqueados += 1;
        }
    }
    bloqueados as f32 / 5.0
}

// ---------------------------------------------------------------------------------------------
// Audição
// ---------------------------------------------------------------------------------------------

/// Configuração da audição.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HearingConfig {
    /// Nível mínimo percebido, dB.
    pub limiar_db: f32,
    /// Perda quando o caminho até a fonte está bloqueado, dB.
    pub perda_oclusao_db: f32,
    /// Distância máxima considerada, m.
    pub alcance: f32,
}

impl Default for HearingConfig {
    fn default() -> Self {
        Self {
            limiar_db: 15.0,
            perda_oclusao_db: 15.0,
            alcance: 80.0,
        }
    }
}

/// Som percebido por um ouvinte.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PerceivedSound {
    /// Tipo do evento que fez o som (`physics.impact`, `body.step`, `dialog.line`...).
    pub tipo: String,
    /// Quem fez (entidade, fonte de clima ou `sim`).
    pub fonte: String,
    /// Posição da fonte.
    pub pos: Vec3,
    /// Direção do ouvinte até a fonte (unitária).
    pub direcao: Vec3,
    /// Distância, m.
    pub distancia: f32,
    /// Nível na fonte a 1 m, dB.
    pub nivel_fonte_db: f32,
    /// Nível percebido, dB.
    pub nivel_db: f32,
    /// O caminho até a fonte estava bloqueado.
    pub ocluido: bool,
    /// Material envolvido (impacto, passo).
    pub material: Option<String>,
    /// Texto falado (falas).
    pub texto: Option<String>,
    /// Passo do evento.
    pub passo: u64,
}

/// Nível de um evento na fonte (dB a 1 m), posição, material e texto; `None` = não faz som.
pub fn sound_source<G: SceneGame>(
    world: &World<G>,
    ev: &WorldEvent,
) -> Option<(f32, Vec3, Option<String>, Option<String>)> {
    let pos_dado = ev.dados.get("pos").and_then(Value::as_vec3);
    let mat = |m: MaterialId| Some(world.materiais.name(m).to_string());
    if let Some(f) = &ev.fisica {
        return match f {
            SimEvent::Impact {
                pos,
                impulse,
                material,
                ..
            } => Some((
                (70.0 + 20.0 * impulse.max(1e-6).log10()).clamp(25.0, 130.0),
                *pos,
                mat(*material),
                None,
            )),
            SimEvent::Break { pos, material, .. } => Some((85.0, *pos, mat(*material), None)),
            SimEvent::Splash {
                pos,
                speed,
                material,
            } => Some((
                (50.0 + 20.0 * speed.max(0.1).log10()).clamp(30.0, 100.0),
                *pos,
                mat(*material),
                None,
            )),
            SimEvent::Ignition { pos, material, .. } => Some((45.0, *pos, mat(*material), None)),
            SimEvent::Extinguish { pos, .. } => Some((35.0, *pos, None, None)),
            SimEvent::PhaseChange { .. } => None,
        };
    }
    let pos_entidade = || {
        pos_dado
            .or_else(|| world.entity_position(&ev.origem))
            .or_else(|| world.entity_position(&ev.alvo))
    };
    match ev.tipo.as_str() {
        "body.step" => {
            let m = ev
                .dados
                .get("massa")
                .and_then(Value::as_f32)
                .unwrap_or(70.0);
            let material = ev
                .dados
                .get("material")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            Some((
                (40.0 + 10.0 * (m.max(0.1) / 70.0).log10()).clamp(20.0, 70.0),
                pos_entidade()?,
                material,
                None,
            ))
        }
        "body.fell" => Some((70.0, pos_entidade()?, None, None)),
        "dialog.line" | "game.dialog" | "game.dialogo" => {
            let texto = ev
                .dados
                .get("texto")
                .or_else(|| ev.dados.get("fala"))
                .and_then(Value::as_str)
                .map(str::to_string);
            let nivel = ev
                .dados
                .get("volume_db")
                .and_then(Value::as_f32)
                .unwrap_or(60.0);
            Some((nivel, pos_entidade()?, None, texto))
        }
        "climate.rain_start" => Some((45.0, pos_dado?, Some("agua".into()), None)),
        "climate.ignition" => Some((50.0, pos_dado?, None, None)),
        _ => None,
    }
}

/// Sons dos `eventos` percebidos por um ouvinte em `ouvinte` (ignorando o corpo dele na
/// oclusão), do mais alto ao mais baixo.
pub fn hear<G: SceneGame>(
    world: &World<G>,
    ouvinte: Vec3,
    ignorar: BodyId,
    cfg: &HearingConfig,
    eventos: &[WorldEvent],
) -> Vec<PerceivedSound> {
    let mut out = Vec::new();
    for ev in eventos {
        let Some((l0, pos, material, texto)) = sound_source(world, ev) else {
            continue;
        };
        let delta = pos - ouvinte;
        let d = delta.length();
        if d > cfg.alcance {
            continue;
        }
        let dir = if d > 1e-6 { delta / d } else { Vec3::Z };
        let mut nivel = l0 - 20.0 * d.max(1.0).log10();
        let mut ocluido = false;
        if d > 0.5 {
            let corpo_fonte = world.entity(&ev.origem).map_or(BodyId::NONE, |e| e.corpo);
            let f = obstruction(world, ouvinte, pos - dir * 0.25, ignorar, corpo_fonte, 0.06);
            if f >= 0.5 {
                ocluido = true;
                nivel -= cfg.perda_oclusao_db * f;
            }
        }
        if nivel < cfg.limiar_db {
            continue;
        }
        out.push(PerceivedSound {
            tipo: ev.tipo.clone(),
            fonte: ev.origem.clone(),
            pos,
            direcao: dir,
            distancia: d,
            nivel_fonte_db: l0,
            nivel_db: nivel,
            ocluido,
            material,
            texto,
            passo: ev.passo,
        });
    }
    out.sort_by(|a, b| {
        b.nivel_db
            .total_cmp(&a.nivel_db)
            .then(a.passo.cmp(&b.passo))
            .then(a.tipo.cmp(&b.tipo))
    });
    out
}

/// Sons do último passo percebidos pela cabeça de uma entidade.
pub fn entity_hearing<G: SceneGame>(
    world: &World<G>,
    entidade: &str,
    cfg: &HearingConfig,
) -> Option<Vec<PerceivedSound>> {
    let (p, _) = head_eye_pose(world, entidade)?;
    let corpo = world.entity(entidade).map_or(BodyId::NONE, |e| e.corpo);
    Some(hear(world, p, corpo, cfg, &world.events))
}

// ---------------------------------------------------------------------------------------------
// Percepção
// ---------------------------------------------------------------------------------------------

/// Entidade vista.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SeenEntity {
    /// Id.
    pub id: String,
    /// Tipo (`corpo`, `asset`, `marcador`...).
    pub tipo: String,
    /// Etiquetas.
    pub tags: Vec<String>,
    /// Posição.
    pub posicao: Vec3,
    /// Distância dos olhos, m.
    pub distancia: f32,
    /// Ângulo horizontal a partir da frente (positivo = esquerda), rad.
    pub azimute: f32,
    /// Ângulo vertical (positivo = acima), rad.
    pub elevacao: f32,
    /// Nada bloqueia o caminho dos olhos até ela.
    pub linha_de_visada: bool,
}

/// Configuração da percepção.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PerceptionConfig {
    /// Visão (também define o campo de visão e o alcance das entidades vistas).
    pub visao: VisionConfig,
    /// Audição.
    pub audicao: HearingConfig,
    /// Inclui a imagem de visão.
    pub com_imagem: bool,
    /// Só entidades com linha de visada.
    pub so_visiveis: bool,
}

/// Percepção de uma entidade (o que o adaptador do ModBridge entrega ao agente).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Perception {
    /// Quem percebe.
    pub entidade: String,
    /// Olhos.
    pub olhos: Vec3,
    /// Rotação da cabeça.
    pub rotacao: Quat,
    /// Entidades dentro do campo de visão e do alcance, da mais perto à mais longe.
    pub vistos: Vec<SeenEntity>,
    /// Sons do último passo.
    pub sons: Vec<PerceivedSound>,
    /// Imagem de visão (se pedida).
    pub visao: Option<VisionImage>,
}

/// Percepção completa de uma entidade.
pub fn perceive<G: SceneGame>(
    world: &World<G>,
    entidade: &str,
    cfg: &PerceptionConfig,
) -> Option<Perception> {
    let (olhos, cabeca) = head_eye_pose(world, entidade)?;
    let rot = cfg.visao.gaze(cabeca);
    let proprio = world.entity(entidade).map_or(BodyId::NONE, |e| e.corpo);
    let inv = rot.conjugate();
    let meio_h = cfg.visao.fov_graus.clamp(1.0, 179.0).to_radians() * 0.5;
    let meio_v =
        (meio_h.tan() * cfg.visao.altura.max(1) as f32 / cfg.visao.largura.max(1) as f32).atan();
    let mut vistos = Vec::new();
    for e in world.entities.values() {
        if e.id == entidade
            || !e.vivo
            || matches!(
                e.tipo.as_str(),
                "camera" | "luz" | "fonte" | "pintura" | "regiao" | "prefab"
            )
            || e.grupo.as_deref() == Some(entidade)
        {
            continue;
        }
        let Some(p) = world.entity_position(&e.id) else {
            continue;
        };
        let delta = p - olhos;
        let d = delta.length();
        if d > cfg.visao.alcance || d < 1e-4 {
            continue;
        }
        let local = inv * (delta / d);
        let azimute = local.x.atan2(local.z);
        let elevacao = local.y.clamp(-1.0, 1.0).asin();
        if local.z <= 0.0 || azimute.abs() > meio_h || elevacao.abs() > meio_v {
            continue;
        }
        let los = obstruction(world, olhos, p, proprio, e.corpo, 0.04) < 0.5;
        if cfg.so_visiveis && !los {
            continue;
        }
        vistos.push(SeenEntity {
            id: e.id.clone(),
            tipo: e.tipo.clone(),
            tags: e.tags.clone(),
            posicao: p,
            distancia: d,
            azimute,
            elevacao,
            linha_de_visada: los,
        });
    }
    vistos.sort_by(|a, b| a.distancia.total_cmp(&b.distancia).then(a.id.cmp(&b.id)));
    let sons = hear(world, olhos, proprio, &cfg.audicao, &world.events);
    let visao = cfg
        .com_imagem
        .then(|| vision_from(world, olhos, rot, proprio, &cfg.visao));
    Some(Perception {
        entidade: entidade.to_string(),
        olhos,
        rotacao: rot,
        vistos,
        sons,
        visao,
    })
}
