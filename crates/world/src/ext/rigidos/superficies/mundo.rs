//! Deformação e sujeira nas entidades vivas: consultas, comandos, partes que se soltam e quadro.

use super::super::{Def, Ente, RigidosExtension, animacao};
use super::{
    Canal, CelulaSuperficie, EstadoParte, Estrago, Grupo, MapaSuperficie, Pancada, Superficie,
    SuperficieQuadro,
};
use crate::quadro::QuadroMundo;
use crate::scene::{
    EntityKind, FisicaDef, FormaColisor, ModeloDef, SceneEntity, SceneGame, SuperficieModelo,
    TipoCorpo,
};
use crate::world::{World, WorldEvent};
use glam::{Mat4, Vec3};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use visual::Modelo;

/// Quanto uma peça caída fica no mundo, s.
const PECA_S: f64 = 20.0;
/// E a que distância de todos os jogadores ela some antes, m.
const PECA_LONGE: f32 = 120.0;
/// Peças caídas ao mesmo tempo.
const MAX_PECAS: usize = 12;

/// O que uma parte recém-solta traz do modelo de origem.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(in super::super) struct Nascente {
    pub(in super::super) velocidade: Vec3,
    pub(in super::super) angular: Vec3,
    pub(in super::super) superficie: Superficie,
}

/// Nós que se desenham e colidem com [`ModeloDef::apenas`] e as partes que saíram.
pub(in super::super) fn nos_presentes(
    m: &Modelo,
    apenas: &str,
    s: Option<&Superficie>,
) -> Vec<bool> {
    let mut v: Vec<(bool, bool)> = Vec::with_capacity(m.nos.len());
    for no in &m.nos {
        let (dentro, sumiu) = no
            .pai
            .and_then(|p| v.get(p as usize))
            .copied()
            .unwrap_or((apenas.is_empty(), false));
        let meu = no.nome == apenas;
        let foi = s
            .and_then(|s| s.partes.get(&no.nome))
            .is_some_and(|p| !p.estado.presente());
        v.push((dentro || meu, sumiu || (foi && !meu)));
    }
    v.into_iter().map(|(a, b)| a && !b).collect()
}

/// O modelo só com a geometria dos nós presentes, para o colisor.
pub(in super::super) fn so_a_parte(m: &Modelo, presentes: &[bool]) -> Modelo {
    let mut malhas = Vec::new();
    let nos = m
        .nos
        .iter()
        .zip(presentes)
        .map(|(n, fica)| {
            let mut n = n.clone();
            n.esqueleto = None;
            n.malha = n
                .malha
                .filter(|_| *fica)
                .and_then(|k| m.malhas.get(k as usize))
                .map(|x| {
                    malhas.push(x.clone());
                    malhas.len() as u32 - 1
                });
            n
        })
        .collect();
    Modelo {
        nos,
        malhas,
        limites: m.limites,
        ..Modelo::default()
    }
}

impl Ente {
    /// Ponto e direção do mundo no modelo em repouso, desfeita a pose dos ossos e das rodas, com o grupo mais
    /// perto do ponto.
    pub(in super::super) fn ao_repouso(
        &self,
        d: &Def<'_>,
        m: &Modelo,
        mapa: &MapaSuperficie,
        p: Vec3,
        v: Vec3,
        d2: bool,
    ) -> (Vec3, Vec3, Grupo) {
        let inversa = self.pose.matrix().inverse();
        let (p, v) = (inversa.transform_point3(p), inversa.transform_vector3(v));
        let mexe = self.animador.is_some() || self.veiculo.is_some();
        if !mexe || mapa.celulas.iter().all(|c| c.grupo == 0) {
            return (p, v, 0);
        }
        let agora = animacao::globais(m, &self.pose_dos_nos(d, m, d2));
        let repouso = animacao::globais(m, &visual::PoseLocal::repouso(m));
        let volta = |g: Grupo| {
            let Some(k) = usize::from(g).checked_sub(1).filter(|k| *k < agora.len()) else {
                return Mat4::IDENTITY;
            };
            repouso[k] * agora[k].inverse()
        };
        let mut melhor = (f32::INFINITY, p, v, 0);
        let mut atual = (Grupo::MAX, Mat4::IDENTITY);
        for c in &mapa.celulas {
            if atual.0 != c.grupo {
                atual = (c.grupo, volta(c.grupo));
            }
            let q = atual.1.transform_point3(p);
            let l = c.centro.distance_squared(q);
            if l < melhor.0 {
                melhor = (l, q, atual.1.transform_vector3(v), c.grupo);
            }
        }
        (melhor.1, melhor.2, melhor.3)
    }
}

/// Tudo que uma operação numa entidade usa.
pub(super) struct Alvo<'a> {
    pub(super) def: &'a ModeloDef,
    pub(super) modelo: Arc<Modelo>,
    pub(super) mapa: Arc<MapaSuperficie>,
    pub(super) material: &'a materials::MaterialDef,
}

impl RigidosExtension {
    pub(super) fn alvo_da_superficie<'a, G: SceneGame>(
        &mut self,
        w: &'a World<G>,
        id: &str,
    ) -> Result<Alvo<'a>, String> {
        let d = w
            .defs
            .get(id)
            .ok_or_else(|| format!("entidade '{id}' não existe"))?;
        let EntityKind::Modelo(def) = &d.kind else {
            return Err(format!("'{id}' não é um modelo"));
        };
        if def.superficie == SuperficieModelo::Desligada {
            return Err(format!("'{id}' tem a superfície desligada"));
        }
        self.modelos.garantir(w.raiz.as_deref(), def);
        let falta = || format!("o modelo de '{id}' não abriu");
        let modelo = self.modelos.achar(def).cloned().ok_or_else(falta)?;
        let mapa = self.modelos.mapa(def).ok_or_else(falta)?;
        let e = self
            .ente(id)
            .ok_or_else(|| format!("entidade híbrida '{id}' não existe"))?;
        Ok(Alvo {
            def,
            modelo,
            mapa,
            material: w.materiais.get(e.material),
        })
    }

    /// Roda `f` com a superfície da entidade e o ponto levado ao repouso.
    fn com_superficie<G: SceneGame, R>(
        &mut self,
        w: &World<G>,
        id: &str,
        ponto: Vec3,
        direcao: Vec3,
        f: impl FnOnce(&mut Superficie, &Alvo<'_>, Vec3, Vec3) -> R,
    ) -> Result<R, String> {
        let a = self.alvo_da_superficie(w, id)?;
        let d2 = w.sim.config.dim == sim_core::Dim::D2;
        let e = self
            .estado
            .as_mut()
            .and_then(|x| x.entes.get_mut(id))
            .ok_or_else(|| format!("entidade híbrida '{id}' não existe"))?;
        let (p, v, _) = match w.defs.get(id).and_then(|d| Def::de(&d.kind)) {
            Some(d) => e.ao_repouso(&d, &a.modelo, &a.mapa, ponto, direcao, d2),
            None => (ponto, direcao, 0),
        };
        let s = e
            .superficie
            .get_or_insert_with(|| Box::new(Superficie::nova(w.sim.step_index)));
        let r = f(s, &a, p, v);
        s.fechar(&a.mapa, &a.material.deformacao, &a.def.partes);
        if s.intacta() {
            e.superficie = None;
        }
        Ok(r)
    }

    pub(in super::super) fn amassar<G: SceneGame>(
        &mut self,
        w: &mut World<G>,
        id: &str,
        ponto: Vec3,
        direcao: Vec3,
        energia: f32,
    ) -> Result<bool, String> {
        let r = self.com_superficie(w, id, ponto, direcao, |s, a, ponto, direcao| {
            if a.def.superficie != SuperficieModelo::Ligada {
                return Estrago::default();
            }
            let p = Pancada {
                ponto,
                direcao,
                energia,
            };
            let grupo = |n: &str| Some(a.mapa.grupo_do_no(a.modelo.no(n)?));
            s.amassar(&a.mapa, &a.material.deformacao, &a.def.partes, grupo, &p)
        })?;
        let mudou = r.fundo > 0.0 || !r.partes.is_empty();
        self.contar_estrago(w, id, r, (ponto, direcao, energia));
        Ok(mudou)
    }

    /// Colisor, eventos e partes soltas de uma pancada. `golpe` = ponto, direção e energia, no mundo.
    pub(super) fn contar_estrago<G: SceneGame>(
        &mut self,
        w: &mut World<G>,
        id: &str,
        r: Estrago,
        (ponto, direcao, energia): (Vec3, Vec3, f32),
    ) {
        if r.fundo > 0.0 {
            if let Some(EntityKind::Modelo(m)) = w.defs.get(id).map(|d| &d.kind) {
                let m = m.clone();
                self.acompanhar(w, id, &m);
            }
            w.emit(
                WorldEvent::new("modelo.deformou", id, "")
                    .with("pos", ponto)
                    .with("direcao", direcao.normalize_or_zero())
                    .with("fundo", r.fundo)
                    .with("raio", r.raio)
                    .with("energia", energia)
                    .with("dano", self.dano(id, "").unwrap_or(0.0)),
            );
        }
        for (parte, estado) in &r.partes {
            self.parte_mudou(w, id, parte, *estado, direcao);
        }
    }

    /// Avisa e, se a parte se soltou, põe no mundo um corpo com ela.
    fn parte_mudou<G: SceneGame>(
        &mut self,
        w: &mut World<G>,
        id: &str,
        parte: &str,
        estado: EstadoParte,
        direcao: Vec3,
    ) {
        let tipo = match estado {
            EstadoParte::Inteira => return,
            EstadoParte::Trincada => "modelo.trincou",
            EstadoParte::Quebrada => "modelo.quebrou",
            EstadoParte::Solta => "modelo.soltou",
        };
        let mut ev = WorldEvent::new(tipo, id, "").with("parte", parte);
        if estado == EstadoParte::Solta
            && let Some(novo) = self.nascer_parte(w, id, parte, direcao)
        {
            ev = ev.with("entidade", novo);
        }
        w.emit(ev);
    }

    fn nascer_parte<G: SceneGame>(
        &mut self,
        w: &mut World<G>,
        id: &str,
        parte: &str,
        direcao: Vec3,
    ) -> Option<String> {
        let velha = w.defs.get(id)?;
        let EntityKind::Modelo(m) = &velha.kind else {
            return None;
        };
        let massa = m.partes.iter().find(|p| p.no == parte)?.massa;
        let est = self.estado.as_mut()?;
        let e = est.entes.get(id)?;
        let mut nome = format!("{id}~{parte}").replace('/', "_");
        while w.defs.contains_key(&nome) || est.nascendo.contains_key(&nome) {
            nome.push('~');
        }
        let tipo_2d = m.fisica.clone().unwrap_or_default();
        let def = ModeloDef {
            apenas: parte.to_string(),
            partes: Vec::new(),
            fisica: Some(FisicaDef {
                tipo: TipoCorpo::Dinamico,
                forma: FormaColisor::Convexo,
                massa: Some(massa.max(0.05)),
                centro: Vec3::ZERO,
                camadas: rigid::Camadas::DESTROCO,
                colide_com: tipo_2d.colide_com,
                ..FisicaDef::default()
            }),
            personagem: None,
            veiculo: None,
            animacao: None,
            juntas: Vec::new(),
            ..(**m).clone()
        };
        let mut superficie = e.superficie.as_deref().cloned().unwrap_or_default();
        superficie.partes.clear();
        let mut novo = SceneEntity::new(&nome, EntityKind::Modelo(Box::new(def)));
        novo.transform = e.pose;
        novo.tags = vec!["parte_solta".into()];
        // sai com o embalo do corpo e um pouco para longe de onde bateu
        let embalo = e.velocidade - direcao.normalize_or_zero() * 0.8 + Vec3::Y * 0.5;
        est.nascendo.insert(
            nome.clone(),
            Nascente {
                velocidade: embalo,
                angular: e.angular,
                superficie,
            },
        );
        // o corpo de origem perde a casca da parte
        est.refazer_colisor.insert(id.to_string());
        w.defs.insert(nome.clone(), novo);
        est.pecas.insert(nome.clone(), w.sim.step_index);
        w.request_rebuild(&nome);
        Some(nome)
    }

    pub(in super::super) fn reparar<G: SceneGame>(
        &mut self,
        w: &mut World<G>,
        id: &str,
        parte: Option<&str>,
    ) -> Result<bool, String> {
        let r =
            self.com_superficie(w, id, Vec3::ZERO, Vec3::ZERO, |s, _, _, _| s.reparar(parte))?;
        if r {
            if let Some(est) = &mut self.estado {
                est.refazer_colisor.insert(id.to_string());
            }
            // a peça volta ao lugar: a que caiu não fica duplicada no chão
            let prefixo = format!("{id}~{}", parte.unwrap_or("").replace('/', "_"));
            let caidas: Vec<String> = w
                .entities
                .values()
                .filter(|e| e.id.starts_with(&prefixo))
                .filter(|e| {
                    w.defs
                        .get(&e.id)
                        .is_some_and(|d| d.tags.iter().any(|t| t == "parte_solta"))
                })
                .map(|e| e.id.clone())
                .collect();
            for x in caidas {
                w.despawn_entity(&x);
            }
            w.emit(WorldEvent::new("modelo.reparado", id, "").with("parte", parte.unwrap_or("")));
        }
        Ok(r)
    }

    pub(in super::super) fn soltar_parte<G: SceneGame>(
        &mut self,
        w: &mut World<G>,
        id: &str,
        parte: &str,
    ) -> Result<bool, String> {
        let novo = self.com_superficie(w, id, Vec3::ZERO, Vec3::ZERO, |s, a, _, _| {
            let d = a
                .def
                .partes
                .iter()
                .find(|p| p.no == parte)
                .ok_or_else(|| format!("'{id}' não tem a parte solta '{parte}'"))?;
            let v = s.partes.entry(parte.to_string()).or_default();
            if !v.estado.presente() {
                return Ok(None);
            }
            v.energia = v.energia.max(d.resistencia);
            v.estado = if d.vidro {
                EstadoParte::Quebrada
            } else {
                EstadoParte::Solta
            };
            s.revisao_forma = s.revisao_forma.wrapping_add(1);
            Ok::<_, String>(Some(v.estado))
        })??;
        if let Some(estado) = novo {
            self.parte_mudou(w, id, parte, estado, Vec3::ZERO);
        }
        Ok(novo.is_some())
    }

    /// Soma `fracao` (−1..1) do canal cheio às células a `raio` do ponto; sem ponto, em todas.
    pub(in super::super) fn sujar<G: SceneGame>(
        &mut self,
        w: &mut World<G>,
        id: &str,
        canal: Option<Canal>,
        fracao: f32,
        onde: Option<(Vec3, f32)>,
        cor: Option<[u8; 3]>,
    ) -> Result<bool, String> {
        let escala = self
            .ente(id)
            .map_or(1.0, |e| e.pose.scale.abs().max_element().max(1e-3));
        let antes = self.medias(id);
        let centro = onde.map_or(Vec3::ZERO, |o| o.0);
        self.com_superficie(w, id, centro, Vec3::ZERO, |s, a, p, _| {
            let onde = onde.map(|(_, r)| (p, r / escala));
            let todos = Canal::TODOS;
            let canais = canal.as_ref().map_or(&todos[..], std::slice::from_ref);
            for c in canais {
                s.pintar(&a.mapa, *c, fracao, onde, cor);
            }
            s.enxugar();
        })?;
        self.avisar_sujeira(w, id, antes);
        Ok(self.medias(id) != antes)
    }

    /// Médias por canal, 0..1.
    pub(in super::super) fn medias(&self, id: &str) -> [f32; 7] {
        self.ente(id)
            .and_then(|e| e.superficie.as_ref())
            .map_or([0.0; 7], |s| s.medias)
    }

    /// `superficie.sujou` e `superficie.limpou` ao cruzar cada quarto do canal, para o jogo não receber um
    /// evento por passo.
    pub(super) fn avisar_sujeira<G: SceneGame>(&self, w: &mut World<G>, id: &str, antes: [f32; 7]) {
        let degrau = |x: f32| (x * 4.0).ceil() as i32;
        let agora = self.medias(id);
        for c in Canal::TODOS {
            let (a, b) = (antes[c as usize], agora[c as usize]);
            if degrau(a) != degrau(b) {
                let tipo = if b > a {
                    "superficie.sujou"
                } else {
                    "superficie.limpou"
                };
                w.emit(
                    WorldEvent::new(tipo, id, "")
                        .with("canal", c.nome())
                        .with("quanto", b),
                );
            }
        }
    }

    /// Dano de 0 a 1 da carroceria (parte vazia) ou de uma parte. `None` = não é um modelo.
    pub(in super::super) fn dano(&self, id: &str, parte: &str) -> Option<f32> {
        let e = self.ente(id)?;
        Some(match &e.superficie {
            None => 0.0,
            Some(s) if parte.is_empty() => s.dano,
            Some(s) => s.danos.get(parte).copied().unwrap_or(0.0),
        })
    }

    /// Estado guardado de uma instância marcada.
    pub fn superficie(&self, id: &str) -> Option<&Superficie> {
        self.ente(id)?.superficie.as_deref()
    }

    /// Mapa de células do modelo de uma entidade.
    pub fn mapa_da_superficie(&self, m: &ModeloDef) -> Option<Arc<MapaSuperficie>> {
        self.modelos.achar_mapa(m).cloned()
    }

    pub(in super::super) fn superficie_no_quadro(
        &self,
        q: &mut QuadroMundo,
        k: usize,
        e: &Ente,
        def: &ModeloDef,
        m: &Modelo,
    ) {
        let Some(s) = &e.superficie else {
            return;
        };
        let Some(mapa) = self.modelos.achar_mapa(def) else {
            return;
        };
        q.modelos[k].superficie = Some(Arc::new(SuperficieQuadro {
            mapa: mapa.clone(),
            celulas: s.celulas.clone(),
            controle: s.controle.clone(),
            revisao_celulas: s.revisao_celulas,
            revisao_forma: s.revisao_forma,
            partes: s
                .partes
                .iter()
                .filter(|(_, p)| p.estado != EstadoParte::Inteira)
                .filter_map(|(n, p)| Some((m.no(n)? as u32, p.estado)))
                .collect(),
            medias: s.medias,
            dano: s.dano,
            danos: s.danos.clone(),
        }));
    }
}

impl RigidosExtension {
    /// Peças caídas: somem depois de [`PECA_S`], longe de quem joga ou quando há demais; e o carro que passa por
    /// uma a joga para o lado, em vez de bater nela.
    pub(in super::super) fn cuidar_das_pecas<G: SceneGame>(&mut self, w: &mut World<G>) {
        let Some(est) = &mut self.estado else {
            return;
        };
        if est.pecas.is_empty() {
            return;
        }
        let passo = w.sim.step_index;
        let vida = (PECA_S / f64::from(w.sim.config.dt)).ceil() as u64;
        let focos = w.lod_foci();
        let onde = |id: &str| w.entities.get(id).map(|e| e.transform.translation);
        let mut saem: Vec<String> = Vec::new();
        for (id, nasceu) in &est.pecas {
            let longe =
                |p: Vec3| !focos.is_empty() && focos.iter().all(|f| f.distance(p) > PECA_LONGE);
            // a recém-solta só entra no mundo no fim do passo
            let nova = passo.saturating_sub(*nasceu) < 10;
            if passo.saturating_sub(*nasceu) > vida || onde(id).map_or(!nova, longe) {
                saem.push(id.clone());
            }
        }
        // sobrando, as mais velhas vão primeiro
        let mut ficam: Vec<(u64, &String)> = est
            .pecas
            .iter()
            .filter(|(id, _)| !saem.contains(id))
            .map(|(id, p)| (*p, id))
            .collect();
        ficam.sort();
        let demais = ficam.len().saturating_sub(MAX_PECAS);
        saem.extend(ficam[..demais].iter().map(|x| x.1.clone()));
        let carros: Vec<(Vec3, Vec3)> = est
            .entes
            .values()
            .filter(|e| e.veiculo.is_some() && !e.suspenso)
            .map(|e| (e.pose.translation, e.velocidade))
            .collect();
        for id in est.pecas.keys().filter(|id| !saem.contains(id)) {
            let (Some(p), Some(c)) = (onde(id), est.entes.get(id).and_then(|e| e.corpo)) else {
                continue;
            };
            // acabou de sair do próprio carro: já leva o embalo dele
            for (q, v) in &carros {
                let d = p - *q;
                let rapida = est.mundo.estado(c).map_or(0.0, |s| s.velocidade.length());
                if d.length() < 2.2 && v.length() > 3.0 && rapida < v.length() * 0.3 {
                    let fora = Vec3::new(d.x, 0.0, d.z).normalize_or(Vec3::X);
                    let nova = *v * 0.4 + fora * 2.0 + Vec3::Y * 1.5;
                    let giro = Vec3::new(nova.z, 1.0, -nova.x);
                    if let Err(e) = est.mundo.definir_velocidade(c, nova, giro) {
                        tracing::warn!("rigidos: peça '{id}': {e}");
                    }
                }
            }
        }
        for id in saem {
            est.pecas.remove(&id);
            w.despawn_entity(&id);
        }
    }

    /// Refaz no lugar o colisor de quem perdeu ou recuperou uma parte.
    pub(in super::super) fn refazer_colisores<G: SceneGame>(&mut self, w: &mut World<G>) {
        let Some(est) = &mut self.estado else {
            return;
        };
        for id in std::mem::take(&mut est.refazer_colisor) {
            if let Some(d) = w.defs.get(&id).cloned()
                && let Err(e) = self.remontar(w, &d)
            {
                tracing::warn!("rigidos: '{id}': {e}");
            }
        }
    }
}

impl<G: SceneGame> World<G> {
    fn superficies(&self) -> Option<&RigidosExtension> {
        self.extension::<RigidosExtension>()
    }

    /// Dano de um modelo, 0 (intacto) a 1 (perdido): da carroceria, com `parte` vazia, ou de uma parte.
    /// `None` = não é um modelo.
    pub fn dano_de(&self, id: &str, parte: &str) -> Option<f32> {
        self.superficies()?.dano(id, parte)
    }

    /// Quanto de um canal cobre o modelo, 0..1. `None` = não é um modelo.
    pub fn sujeira(&self, id: &str, canal: Canal) -> Option<f32> {
        let x = self.superficies()?;
        x.ente(id)?;
        Some(x.medias(id)[canal as usize])
    }

    /// O mesmo que [`World::sujeira`] com [`Canal::Molhado`].
    pub fn molhado(&self, id: &str) -> Option<f32> {
        self.sujeira(id, Canal::Molhado)
    }

    /// O que está grudado no ponto mais perto (do mundo) da superfície de um modelo.
    pub fn superficie_em(&self, id: &str, ponto: Vec3) -> Option<CelulaSuperficie> {
        let x = self.superficies()?;
        let e = x.ente(id)?;
        let d = Def::de(&self.defs.get(id)?.kind)?;
        let (m, mapa) = (
            x.modelos.achar(d.modelo?)?,
            x.modelos.achar_mapa(d.modelo?)?,
        );
        let Some(s) = &e.superficie else {
            return Some(CelulaSuperficie::default());
        };
        let d2 = self.sim.config.dim == sim_core::Dim::D2;
        let (p, _, g) = e.ao_repouso(&d, m, mapa, ponto, Vec3::ZERO, d2);
        let k = mapa.celula(p, g)? as usize;
        Some(s.celulas.get(k).copied().unwrap_or_default())
    }

    /// Amassa um modelo com uma pancada de `energia` joules num ponto do mundo, empurrando na `direcao`.
    /// `Ok(false)` = o material aguentou.
    pub fn amassar(
        &mut self,
        id: &str,
        ponto: Vec3,
        direcao: Vec3,
        energia: f32,
    ) -> Result<bool, String> {
        self.em_superficies(|x, w| x.amassar(w, id, ponto, direcao, energia))
    }

    /// Desamassa tudo, ou devolve uma parte ao lugar. A parte que estava solta no mundo continua lá.
    pub fn reparar(&mut self, id: &str, parte: Option<&str>) -> Result<bool, String> {
        self.em_superficies(|x, w| x.reparar(w, id, parte))
    }

    /// Solta (ou quebra, se for vidro) uma parte de [`ModeloDef::partes`].
    pub fn soltar_parte(&mut self, id: &str, parte: &str) -> Result<bool, String> {
        self.em_superficies(|x, w| x.soltar_parte(w, id, parte))
    }

    /// Soma `fracao` do canal cheio (negativa tira) às células a até `raio` do ponto do mundo; sem `onde`, no
    /// modelo todo; sem `canal`, em todos. Não tira nem põe massa no meio: é o pincel do editor e das regras.
    pub fn sujar(
        &mut self,
        id: &str,
        canal: Option<Canal>,
        fracao: f32,
        onde: Option<(Vec3, f32)>,
        cor: Option<[u8; 3]>,
    ) -> Result<bool, String> {
        self.em_superficies(|x, w| x.sujar(w, id, canal, fracao, onde, cor))
    }

    fn em_superficies(
        &mut self,
        f: impl FnOnce(&mut RigidosExtension, &mut World<G>) -> Result<bool, String>,
    ) -> Result<bool, String> {
        self.with_extension::<RigidosExtension, _>(f)
            .unwrap_or_else(|| Err("a extensão 'rigidos' não está no mundo".into()))
    }
}
