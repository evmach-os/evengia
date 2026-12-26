//! Agente de corpo: a ponte entre uma política ([`Mlp`](crate::Mlp)) e um corpo articulado do
//! `world` (extensão `corpos`). Usado pelos ambientes [`crate::envs::Criatura`] e
//! [`crate::envs::Humano`] e, no jogo, pela [`crate::politicas::PolicyExtension`] — o mesmo
//! código monta a observação e aplica a ação nos três, então uma política treinada se comporta
//! igual no treino e na engine.
//!
//! Observação ([`CorpoAgente::observe`]):
//! - os sensores do corpo ([`bodies::BodySensors::to_vec`]: propriocepção — ângulos, velocidades,
//!   comprimentos, tensões e ativações dos músculos, orientação do tronco e da cabeça, velocidade
//!   e altura do centro de massa —, contato de cada osso, temperatura, dano e dor);
//! - o relógio do CPG (`sen`, `cos` da fase global), que dá ritmo mesmo no modo de músculos;
//! - opcional: visão ([`world::senses::entity_vision`], profundidade e temperatura por pixel) e
//!   audição ([`world::senses::entity_hearing`], os sons mais fortes no referencial da cabeça).
//!
//! Ação ([`ModoAcao`]), sempre normalizada em `[-1, 1]` na saída da política:
//! - [`ModoAcao::Residual`]: correção sobre o controlador de marcha feito à mão
//!   ([`bodies::GaitController`]: CPG + cinemática inversa das pernas, postura e força
//!   separadas): velocidade, frequência e altura do passo globais e, por perna, somas aos alvos
//!   de quadril, joelho e tornozelo. Ação zero = o controlador à mão; a política aprende só o que
//!   falta;
//! - [`ModoAcao::Musculos`]: excitação de cada músculo, `(a + 1) / 2` em 0..1;
//! - [`ModoAcao::Cpg`]: modulação de um gerador central de padrões, uma fase por perna com as
//!   defasagens do padrão de marcha do `bodies` (trote, passo...): frequência global e, por perna,
//!   amplitude e viés do quadril, amplitude e viés do joelho e desvio de fase. Os alvos de
//!   articulação viram excitações por ponto de equilíbrio
//!   ([`bodies::control::equilibrium_activations`]), como no `GaitController`.
//!
//! As excitações vão para o mundo por [`world::InputEvent::Musculos`] (o controle do corpo passa a
//! externo), então um replay gravado com [`world::ReplayRecorder`] reproduz a política.

use crate::env::{ActionSpec, ObservationSpec};
use bodies::control::{clamp_activations, equilibrium_activations};
use bodies::{BodyInstance, BodyKinematics, BodySensors, GaitController, GaitPattern, PoseTargets};
use serde::{Deserialize, Serialize};
use sim_core::{Quat, Vec3};
use std::f32::consts::TAU;
use world::{HearingConfig, InputEvent, VisionConfig, World};

/// Como a ação da política vira excitação muscular.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModoAcao {
    /// Excitação direta de cada músculo.
    Musculos,
    /// Modulação de um CPG (uma fase por perna) por ponto de equilíbrio.
    #[default]
    Cpg,
    /// Correção residual sobre o controlador de marcha feito à mão (ver o módulo).
    Residual,
}

impl ModoAcao {
    /// Nome curto (`musculos`, `cpg`, `residual`).
    pub fn nome(self) -> &'static str {
        match self {
            ModoAcao::Musculos => "musculos",
            ModoAcao::Cpg => "cpg",
            ModoAcao::Residual => "residual",
        }
    }

    /// Lê o nome curto.
    pub fn from_nome(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "musculos" | "músculos" | "muscles" => Some(ModoAcao::Musculos),
            "cpg" => Some(ModoAcao::Cpg),
            "residual" | "marcha" => Some(ModoAcao::Residual),
            _ => None,
        }
    }
}

/// Faixas da ação residual (a política escolhe dentro delas).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ResidualConfig {
    /// Velocidade relativa da marcha com ação zero.
    pub velocidade: f32,
    /// Variação relativa máxima da velocidade (`× (1 ± isto)`).
    pub var_velocidade: f32,
    /// Variação máxima da frequência, em oitavas (`× 2^(±isto)`).
    pub var_frequencia: f32,
    /// Variação relativa máxima da altura do passo.
    pub var_altura: f32,
    /// Correção máxima de cada alvo de articulação, rad.
    pub correcao: f32,
    /// Ajuda só de lado (rolamento) nos bípedes sagitais: a frente-trás fica com os músculos.
    pub ajuda_so_lado: bool,
}

impl Default for ResidualConfig {
    fn default() -> Self {
        Self {
            velocidade: 1.0,
            var_velocidade: 0.5,
            var_frequencia: 0.3,
            var_altura: 0.5,
            correcao: 0.25,
            ajuda_so_lado: false,
        }
    }
}

/// Faixas do CPG (a política escolhe dentro delas).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CpgConfig {
    /// Frequência base do ciclo, Hz (a política multiplica por `2^(±0,75)`).
    pub frequencia: f32,
    /// Amplitude máxima do quadril, rad.
    pub amp_quadril: f32,
    /// Viés máximo do quadril, rad.
    pub vies_quadril: f32,
    /// Amplitude máxima de flexão do joelho no balanço, rad.
    pub amp_joelho: f32,
    /// Viés máximo do joelho, rad.
    pub vies_joelho: f32,
    /// Desvio máximo da fase de cada perna, ciclos.
    pub desvio_fase: f32,
    /// Pré-tensão do ponto de equilíbrio (fração da fibra ótima).
    pub pretensao: f32,
    /// Padrão de marcha (defasagens entre as pernas).
    pub padrao: GaitPattern,
}

impl Default for CpgConfig {
    fn default() -> Self {
        Self {
            frequencia: 1.5,
            amp_quadril: 0.6,
            vies_quadril: 0.3,
            amp_joelho: 0.8,
            vies_joelho: 0.3,
            desvio_fase: 0.25,
            pretensao: 0.01,
            padrao: GaitPattern::Auto,
        }
    }
}

/// Configuração do agente de corpo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CorpoConfig {
    /// Modo da ação.
    pub modo: ModoAcao,
    /// Faixas do CPG (também dá o relógio da observação no modo de músculos).
    pub cpg: CpgConfig,
    /// Faixas da ação residual sobre o controlador de marcha.
    pub residual: ResidualConfig,
    /// Visão na observação (`None` = sem visão).
    pub visao: Option<VisionConfig>,
    /// Audição na observação (`None` = sem audição): os `sons` mais fortes.
    pub audicao: Option<HearingConfig>,
    /// Quantos sons entram na observação (4 valores cada).
    pub sons: usize,
    /// Ajuda externa que mantém o tronco na orientação do spawn (0 = só músculos), ver
    /// [`bodies::assist_upright`].
    pub ajuda: f32,
    /// Frente do corpo no espaço do corpo (`None` = a do `bodies`, +Z). Modelos do OpenSim olham
    /// para +X.
    pub frente: Option<Vec3>,
}

impl Default for CorpoConfig {
    fn default() -> Self {
        Self {
            modo: ModoAcao::Cpg,
            cpg: CpgConfig::default(),
            residual: ResidualConfig::default(),
            visao: None,
            audicao: None,
            sons: 4,
            ajuda: 0.0,
            frente: None,
        }
    }
}

/// Erros do agente de corpo.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum CorpoErro {
    /// A entidade não tem corpo ativo.
    #[error("a entidade '{0}' não tem corpo ativo no mundo")]
    SemCorpo(String),
    /// O corpo não tem pernas que o CPG saiba mover.
    #[error("o corpo de '{0}' não tem pernas para o CPG (use o modo de músculos)")]
    SemPernas(String),
    /// Falha do mundo ao aplicar a ação.
    #[error("mundo: {0}")]
    Mundo(String),
}

/// Perna do CPG (eixos tirados do `GaitController` do `bodies`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct PernaCpg {
    quadril: usize,
    joelho: usize,
    tornozelo: Option<usize>,
    defasagem: f32,
    eixo_quadril: Vec3,
    sinal_quadril: f32,
    eixo_joelho: Vec3,
    sinal_joelho: f32,
    eixo_tornozelo: Vec3,
}

/// Estado que muda a cada passo (vai no snapshot da extensão de políticas).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct EstadoCorpo {
    /// Fase global do CPG, ciclos (0..1).
    pub fase: f32,
    /// Últimas excitações aplicadas (no modo residual, a força de cada músculo seguida do
    /// comando de postura, ver [`bodies::MuscleDriver`]).
    pub excitacoes: Vec<f32>,
    /// Controlador de marcha do modo residual.
    #[serde(default)]
    pub marcha: Option<GaitController>,
}

/// Agente de um corpo do mundo (ver o módulo).
#[derive(Clone, Debug)]
pub struct CorpoAgente {
    /// Entidade dona do corpo.
    pub entidade: String,
    /// Configuração.
    pub config: CorpoConfig,
    /// Estado dinâmico (fase do CPG, últimas excitações).
    pub estado: EstadoCorpo,
    inst: BodyInstance,
    pernas: Vec<PernaCpg>,
    /// Frequência e altura do passo do controlador de marcha à mão (base do modo residual).
    base_marcha: (f32, f32),
    n_sensores: usize,
    nomes_sensores: Vec<String>,
}

fn instancia<G: world::SceneGame>(world: &World<G>, entidade: &str) -> Option<BodyInstance> {
    let r = world.bodies_extension()?.body(entidade)?;
    r.ativo.then(|| r.instancia.clone())
}

impl CorpoAgente {
    /// Agente para o corpo da entidade.
    pub fn new<G: world::SceneGame>(
        world: &World<G>,
        entidade: &str,
        config: CorpoConfig,
    ) -> Result<Self, CorpoErro> {
        let inst =
            instancia(world, entidade).ok_or_else(|| CorpoErro::SemCorpo(entidade.into()))?;
        let g = GaitController::new(&inst, config.cpg.padrao);
        let pernas: Vec<PernaCpg> = g
            .legs
            .iter()
            .map(|gl| {
                let leg = &inst.legs[gl.leg];
                let sinal_quadril = match config.frente {
                    Some(f) => {
                        let hip = &inst.joints[leg.joints[0]];
                        let alavanca = inst.bones[leg.foot].rest_centroid - hip.anchor_body;
                        if gl.hip_axis.cross(alavanca).dot(f) >= 0.0 {
                            1.0
                        } else {
                            -1.0
                        }
                    }
                    None => gl.hip_forward,
                };
                PernaCpg {
                    quadril: leg.joints[0],
                    joelho: leg.joints[1],
                    tornozelo: leg.joints.get(2).copied(),
                    defasagem: gl.offset,
                    eixo_quadril: gl.hip_axis,
                    sinal_quadril,
                    eixo_joelho: gl.knee_axis,
                    sinal_joelho: gl.knee_flex,
                    eixo_tornozelo: gl.ankle_axis,
                }
            })
            .collect();
        if matches!(config.modo, ModoAcao::Cpg | ModoAcao::Residual) && pernas.is_empty() {
            return Err(CorpoErro::SemPernas(entidade.into()));
        }
        let n_sensores = BodySensors::len_for(&inst);
        let nomes_sensores = BodySensors::labels(&inst);
        let n_m = inst.muscles.len();
        let marcha = (config.modo == ModoAcao::Residual).then(|| Self::nova_marcha(&inst, &config));
        let base_marcha = (g.frequency, g.step_height);
        Ok(Self {
            entidade: entidade.to_string(),
            config,
            estado: EstadoCorpo {
                fase: 0.0,
                excitacoes: vec![0.0; n_m],
                marcha,
            },
            inst,
            pernas,
            base_marcha,
            n_sensores,
            nomes_sensores,
        })
    }

    /// Controlador de marcha do modo residual, com a frente da configuração.
    fn nova_marcha(inst: &BodyInstance, config: &CorpoConfig) -> GaitController {
        let mut g = GaitController::new(inst, config.cpg.padrao);
        if let Some(f) = config.frente {
            let plane = g.legs.first().map_or(Vec3::X, |l| l.plane_axis);
            let f = f - plane * f.dot(plane);
            if f.length() > 0.5 {
                g.forward = f.normalize();
            }
        }
        g.speed = config.residual.velocidade;
        g
    }

    /// Relê a instância do corpo (depois de restaurar um snapshot ou de o corpo voltar ao nível
    /// ativo com outros índices de partícula).
    pub fn refresh<G: world::SceneGame>(&mut self, world: &World<G>) -> Result<(), CorpoErro> {
        self.inst = instancia(world, &self.entidade)
            .ok_or_else(|| CorpoErro::SemCorpo(self.entidade.clone()))?;
        Ok(())
    }

    /// Volta o estado dinâmico ao início (fase 0, excitações zeradas, marcha nova).
    pub fn reset(&mut self) {
        self.estado.fase = 0.0;
        self.estado.excitacoes.iter_mut().for_each(|x| *x = 0.0);
        if self.config.modo == ModoAcao::Residual {
            self.estado.marcha = Some(Self::nova_marcha(&self.inst, &self.config));
        }
    }

    /// A instância do corpo (cópia do início do episódio).
    pub fn instance(&self) -> &BodyInstance {
        &self.inst
    }

    /// Músculos do corpo.
    pub fn muscles(&self) -> usize {
        self.inst.muscles.len()
    }

    /// Pernas que o CPG move.
    pub fn legs(&self) -> usize {
        self.pernas.len()
    }

    fn len_visao(&self) -> usize {
        self.config
            .visao
            .as_ref()
            .map_or(0, |v| 2 * (v.largura * v.altura) as usize)
    }

    fn len_audicao(&self) -> usize {
        if self.config.audicao.is_some() {
            4 * self.config.sons
        } else {
            0
        }
    }

    /// Tamanho da observação.
    pub fn obs_len(&self) -> usize {
        self.n_sensores + 2 + self.len_visao() + self.len_audicao()
    }

    /// Tamanho da ação.
    pub fn action_len(&self) -> usize {
        match self.config.modo {
            ModoAcao::Musculos => self.inst.muscles.len(),
            ModoAcao::Cpg => 1 + 5 * self.pernas.len(),
            ModoAcao::Residual => 3 + 3 * self.pernas.len(),
        }
    }

    /// Especificação da observação.
    pub fn observation_spec(&self) -> ObservationSpec {
        let mut e: Vec<(String, f32, f32)> = self
            .nomes_sensores
            .iter()
            .map(|n| (n.clone(), -f32::INFINITY, f32::INFINITY))
            .collect();
        e.push(("cpg.sen".into(), -1.0, 1.0));
        e.push(("cpg.cos".into(), -1.0, 1.0));
        if let Some(v) = &self.config.visao {
            for canal in ["profundidade", "temperatura"] {
                for y in 0..v.altura {
                    for x in 0..v.largura {
                        e.push((format!("visao.{canal}.{x}.{y}"), -1.0, 1.0));
                    }
                }
            }
        }
        if self.config.audicao.is_some() {
            for k in 0..self.config.sons {
                for c in ["nivel", "dx", "dy", "dz"] {
                    e.push((format!("som{k}.{c}"), -1.0, 1.5));
                }
            }
        }
        ObservationSpec {
            names: e.iter().map(|x| x.0.clone()).collect(),
            low: e.iter().map(|x| x.1).collect(),
            high: e.iter().map(|x| x.2).collect(),
        }
    }

    /// Especificação da ação (o que a política entrega depois de [`ActionSpec::from_unit`]).
    pub fn action_spec(&self) -> ActionSpec {
        match self.config.modo {
            ModoAcao::Musculos => {
                let nomes: Vec<String> = self
                    .inst
                    .muscle_names()
                    .iter()
                    .map(|n| n.to_string())
                    .collect();
                let refs: Vec<&str> = nomes.iter().map(String::as_str).collect();
                ActionSpec::muscles(&refs)
            }
            ModoAcao::Residual => {
                let mut e: Vec<String> = vec![
                    "marcha.velocidade".into(),
                    "marcha.frequencia".into(),
                    "marcha.altura_passo".into(),
                ];
                for k in 0..self.pernas.len() {
                    for c in ["quadril", "joelho", "tornozelo"] {
                        e.push(format!("perna{k}.{c}"));
                    }
                }
                let refs: Vec<(&str, f32, f32)> =
                    e.iter().map(|x| (x.as_str(), -1.0, 1.0)).collect();
                ActionSpec::new(&refs)
            }
            ModoAcao::Cpg => {
                let mut e: Vec<(String, f32, f32)> = vec![("cpg.frequencia".into(), -1.0, 1.0)];
                for k in 0..self.pernas.len() {
                    for c in [
                        "amp_quadril",
                        "vies_quadril",
                        "amp_joelho",
                        "vies_joelho",
                        "fase",
                    ] {
                        e.push((format!("perna{k}.{c}"), -1.0, 1.0));
                    }
                }
                let refs: Vec<(&str, f32, f32)> =
                    e.iter().map(|x| (x.0.as_str(), x.1, x.2)).collect();
                ActionSpec::new(&refs)
            }
        }
    }

    /// Escreve a observação atual em `out` ([`CorpoAgente::obs_len`] valores).
    pub fn observe<G: world::SceneGame>(&self, world: &World<G>, out: &mut [f32]) {
        out.iter_mut().for_each(|x| *x = 0.0);
        let mut k = 0;
        if let Some(s) = world.body_sensors(&self.entidade) {
            for (o, v) in out[..self.n_sensores].iter_mut().zip(s.to_vec()) {
                *o = v;
            }
        }
        k += self.n_sensores;
        out[k] = (TAU * self.estado.fase).sin();
        out[k + 1] = (TAU * self.estado.fase).cos();
        k += 2;
        if let Some(cfg) = &self.config.visao {
            let n = self.len_visao();
            if let Some(img) = world::senses::entity_vision(world, &self.entidade, cfg) {
                for (o, v) in out[k..k + n].iter_mut().zip(img.to_vec()) {
                    *o = v.clamp(-1.0, 1.0);
                }
            }
            k += n;
        }
        if let Some(cfg) = &self.config.audicao {
            let mut sons =
                world::senses::entity_hearing(world, &self.entidade, cfg).unwrap_or_default();
            sons.sort_by(|a, b| b.nivel_db.total_cmp(&a.nivel_db).then(a.tipo.cmp(&b.tipo)));
            let rot = world
                .head_eye_pose(&self.entidade)
                .map_or(Quat::IDENTITY, |(_, q)| q);
            for (j, s) in sons.iter().take(self.config.sons).enumerate() {
                let d = rot.inverse() * s.direcao;
                let base = k + 4 * j;
                out[base] = (s.nivel_db / 100.0).clamp(0.0, 1.5);
                out[base + 1] = d.x;
                out[base + 2] = d.y;
                out[base + 3] = d.z;
            }
        }
    }

    /// Observação alocada (conveniência).
    pub fn observation<G: world::SceneGame>(&self, world: &World<G>) -> Vec<f32> {
        let mut v = vec![0.0; self.obs_len()];
        self.observe(world, &mut v);
        v
    }

    /// Converte a ação (já na faixa de [`CorpoAgente::action_spec`]) em excitações, avança o
    /// relógio do CPG em `dt` e devolve as excitações (também em `estado.excitacoes`).
    pub fn excitations<G: world::SceneGame>(
        &mut self,
        world: &World<G>,
        action: &[f32],
        dt: f32,
    ) -> &[f32] {
        let n_m = self.inst.muscles.len();
        self.estado.excitacoes.resize(n_m, 0.0);
        let get = |i: usize| -> f32 {
            let v = action.get(i).copied().unwrap_or(0.0);
            if v.is_finite() { v } else { 0.0 }
        };
        match self.config.modo {
            ModoAcao::Residual => {
                let r = &self.config.residual;
                let u = |i: usize| get(i).clamp(-1.0, 1.0);
                let inst = &self.inst;
                let g = self
                    .estado
                    .marcha
                    .get_or_insert_with(|| Self::nova_marcha(inst, &self.config));
                g.speed = (r.velocidade * (1.0 + r.var_velocidade * u(0))).clamp(0.0, 1.5);
                g.frequency = self.base_marcha.0 * (r.var_frequencia * u(1)).exp2();
                g.step_height = self.base_marcha.1 * (1.0 + r.var_altura * u(2)).max(0.0);
                g.residual.clear();
                g.residual
                    .extend((0..3 * g.legs.len()).map(|k| r.correcao * u(3 + k)));
                let kin = BodyKinematics::compute(inst, &world.sim);
                g.compute(inst, &world.sim, &kin, dt);
                self.estado.excitacoes.clear();
                self.estado.excitacoes.extend_from_slice(&g.excitation);
                self.estado.fase = g.legs.first().map_or(0.0, |l| l.phase);
            }
            ModoAcao::Musculos => {
                for (i, e) in self.estado.excitacoes.iter_mut().enumerate() {
                    *e = get(i).clamp(0.0, 1.0);
                }
                let f = self.config.cpg.frequencia;
                self.estado.fase = (self.estado.fase + f * dt).rem_euclid(1.0);
            }
            ModoAcao::Cpg => {
                let c = &self.config.cpg;
                let u = |i: usize| get(i).clamp(-1.0, 1.0);
                let freq = c.frequencia * (0.75 * u(0)).exp2();
                let mut alvo = PoseTargets::rest(&self.inst);
                for (k, p) in self.pernas.iter().enumerate() {
                    let b = 1 + 5 * k;
                    let amp_q = c.amp_quadril * 0.5 * (u(b) + 1.0);
                    let vies_q = c.vies_quadril * u(b + 1);
                    let amp_j = c.amp_joelho * 0.5 * (u(b + 2) + 1.0);
                    let vies_j = c.vies_joelho * u(b + 3);
                    let fase = self.estado.fase + p.defasagem + c.desvio_fase * u(b + 4);
                    let (s, co) = (TAU * fase).sin_cos();
                    let q = vies_q + amp_q * s;
                    let j = vies_j + amp_j * co.max(0.0);
                    alvo.rotation[p.quadril] =
                        Quat::from_axis_angle(p.eixo_quadril, p.sinal_quadril * q);
                    alvo.rotation[p.joelho] =
                        Quat::from_axis_angle(p.eixo_joelho, p.sinal_joelho * j);
                    if let Some(t) = p.tornozelo {
                        // pé paralelo ao chão (compensa quadril + joelho no plano sagital)
                        let soma = p.eixo_quadril.x * p.sinal_quadril * q
                            + p.eixo_joelho.x * p.sinal_joelho * j;
                        if p.eixo_tornozelo.x.abs() > 0.5 {
                            alvo.rotation[t] =
                                Quat::from_axis_angle(p.eixo_tornozelo, -soma / p.eixo_tornozelo.x);
                        }
                    }
                }
                let kin = BodyKinematics::compute(&self.inst, &world.sim);
                let ex = &mut self.estado.excitacoes;
                ex.iter_mut().for_each(|x| *x = 0.0);
                equilibrium_activations(
                    &self.inst,
                    &world.sim,
                    &kin,
                    &alvo.rotation,
                    c.pretensao,
                    ex,
                );
                clamp_activations(ex);
                self.estado.fase = (self.estado.fase + freq * dt).rem_euclid(1.0);
            }
        }
        &self.estado.excitacoes
    }

    /// Aplica a ação no mundo: calcula as excitações, manda por [`InputEvent::Musculos`] e, se
    /// `config.ajuda > 0`, aplica a ajuda externa. Devolve o evento aplicado (para gravar replay).
    pub fn act<G: world::SceneGame>(
        &mut self,
        world: &mut World<G>,
        action: &[f32],
    ) -> Result<InputEvent, CorpoErro> {
        let dt = world.sim.config.dt;
        let ex = self.excitations(world, action, dt).to_vec();
        let ev = InputEvent::Musculos {
            entidade: self.entidade.clone(),
            ativacoes: ex.clone(),
        };
        world
            .apply_input(&ev)
            .map_err(|e| CorpoErro::Mundo(e.to_string()))?;
        // com postura e força separadas (2n valores), o corpo recebe as duas metades (a entrada
        // externa do mundo guarda só uma excitação por músculo)
        if ex.len() > self.inst.muscles.len()
            && let Some(r) = world
                .extension_mut::<world::BodiesExtension>()
                .and_then(|b| b.body_mut(&self.entidade))
        {
            r.externas = ex;
            r.externas_recebidas = true;
            r.controle = world::BodyControl::Externo;
        }
        self.assist(world);
        Ok(ev)
    }

    /// Ajuda externa (se ligada), aplicada antes do passo: tronco na vertical (só inclinação;
    /// com `residual.ajuda_so_lado`, só de lado).
    pub fn assist<G: world::SceneGame>(&self, world: &mut World<G>) {
        if self.config.ajuda <= 0.0 {
            return;
        }
        let kin = BodyKinematics::compute(&self.inst, &world.sim);
        let dt = world.sim.config.dt;
        let gains = bodies::AssistGains {
            amount: self.config.ajuda.clamp(0.0, 1.0),
            upright: 150.0,
            com: 0.0,
            damping: 1.0,
        };
        let frente = self.config.frente.unwrap_or(self.inst.forward_body);
        let pitch = if self.config.residual.ajuda_so_lado {
            0.0
        } else {
            1.0
        };
        bodies::balance::assist_upright_axes(
            &self.inst,
            &mut world.sim,
            &kin,
            dt,
            &gains,
            self.inst.spawn.rotation,
            frente,
            pitch,
            1.0,
        );
    }

    /// Centro de massa atual.
    pub fn center_of_mass<G: world::SceneGame>(&self, world: &World<G>) -> Vec3 {
        self.inst.center_of_mass(&world.sim)
    }

    /// Vetor "para cima" do tronco (y = 1 em pé, ≤ 0 deitado de lado ou de costas).
    pub fn trunk_up<G: world::SceneGame>(&self, world: &World<G>) -> Vec3 {
        let (_, q) = self.inst.bone_pose(&world.sim, self.inst.root);
        (q * self.inst.spawn.rotation.inverse()) * Vec3::Y
    }

    /// Altura da partícula mais baixa do corpo (a sola dos pés em pé).
    pub fn lowest_point<G: world::SceneGame>(&self, world: &World<G>) -> f32 {
        self.inst
            .particles
            .iter()
            .filter(|&&i| world.sim.particles.is_alive(i))
            .map(|&i| world.sim.particles.pos[i as usize].y)
            .fold(f32::INFINITY, f32::min)
    }

    /// Frente do corpo no mundo, na pose do spawn.
    pub fn forward(&self) -> Vec3 {
        let f = self.config.frente.unwrap_or(self.inst.forward_body);
        (self.inst.spawn.rotation * f).normalize_or_zero()
    }
}
