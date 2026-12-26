//! Batidas que amassam: a energia de cada choque, como ela se divide e o colisor que acompanha a chapa.

use super::super::{Estado, RigidosExtension, formas};
use super::esmagar::Face;
use super::{Grupo, MapaSuperficie, PASSO_CONTROLE, Superficie, so_a_parte};
use crate::scene::{
    DanoVeiculoDef, EntityKind, FormaColisor, ModeloDef, SceneGame, SuperficieModelo,
};
use crate::world::World;
use glam::Vec3;
use materials::DeformacaoDef;
use rigid::{CorpoId, Filtro, Forma};

/// Aproximação mínima para um choque marcar, m/s.
const BATE_MIN: f32 = 1.2;
/// Uma batida se espalha por alguns passos: os impulsos do mesmo par dentro deste tempo são uma só, s.
const JANELA_S: f64 = 0.2;
/// De quanto atrás da lataria sai o raio que mede a folga, m: o contato já pode ter entrado um pouco.
const RECUO_DO_RAIO: f32 = 0.5;
/// O colisor acompanha a partir desta mudança, m.
const REFAZ_COLISOR: f32 = 0.01;

/// O que uma batida faz numa entidade, no mundo.
struct Golpe {
    id: String,
    corpo: CorpoId,
    ponto: Vec3,
    direcao: Vec3,
    energia: f32,
    /// Fração da batida que coube a este corpo, massa reduzida e impulso antes e depois deste choque.
    parte: f32,
    massa: f32,
    impulsos: (f32, f32),
}

impl Golpe {
    /// A energia que passa do que uma batida a `piso` m/s teria.
    fn mecanica(&self, piso: f32) -> f32 {
        let sobra = |j: f32| (0.5 * j * j / self.massa - 0.5 * self.massa * piso * piso).max(0.0);
        self.parte * (sobra(self.impulsos.1) - sobra(self.impulsos.0))
    }
}

impl Superficie {
    /// Quanto um ponto do modelo em repouso saiu do lugar.
    pub fn deslocamento(&self, mapa: &MapaSuperficie, p: Vec3) -> Vec3 {
        mapa.deslocamento(&self.controle, p)
    }

    /// O que sobra da força do motor e da velocidade máxima, e quanto as rodas puxam para um lado, graus. O lado é
    /// o que a frente amassada entortou; mesmo com perda total o carro anda e obedece.
    pub(in super::super) fn efeito_no_veiculo(&self, d: &DanoVeiculoDef) -> (f32, f32, f32) {
        let dano = self.dano_mecanico;
        let forca = 1.0 - (d.potencia * dano).clamp(0.0, 0.8);
        let velocidade = 1.0 - (d.velocidade * dano).clamp(0.0, 0.5);
        let torto: i64 = self.controle.iter().map(|n| i64::from(n[0])).sum();
        let puxa = d.alinhamento.clamp(-10.0, 10.0) * dano * (torto.signum() as f32);
        (forca, velocidade, puxa)
    }
}

/// O colisor com os amassados. `None` = a forma pedida não acompanha (primitiva ou malha parada).
fn forma_amassada(
    forma: Forma,
    centro: Vec3,
    escala: Vec3,
    mapa: &MapaSuperficie,
    s: &Superficie,
) -> Option<Forma> {
    let e = escala.abs().max(Vec3::splat(1e-3)) * escala.signum();
    let mover = |p: Vec<Vec3>| {
        Forma::Casco(
            p.into_iter()
                .map(|p| p + s.deslocamento(mapa, (p + centro) / e) * e)
                .collect(),
        )
    };
    Some(match forma {
        Forma::Casco(p) => mover(p),
        Forma::Composta(v) => Forma::Composta(
            v.into_iter()
                .map(|(t, q, f)| {
                    let f = match f {
                        Forma::Casco(p) => mover(p),
                        f => f,
                    };
                    (t, q, f)
                })
                .collect(),
        ),
        _ => return None,
    })
}

impl Estado {
    fn golpes<G: SceneGame>(&mut self, w: &World<G>, choques: &[rigid::Choque]) -> Vec<Golpe> {
        let passo = w.sim.step_index;
        let janela = (JANELA_S / f64::from(w.sim.config.dt)).ceil() as u64;
        self.batendo
            .retain(|_, (p, _)| passo.saturating_sub(*p) < janela);
        let mut saida = Vec::new();
        for c in choques {
            let (a, b, normal) = (c.a, c.b, c.normal);
            let antes = self.batendo.get(&(a, b)).map(|x| x.1);
            if c.velocidade <= 0.0 || (antes.is_none() && c.velocidade < BATE_MIN) {
                continue;
            }
            // energia = impulso² / 2 massas reduzidas, já descontado o que a mesma batida gastou
            let massa = c.impulso / c.velocidade;
            let ja = antes.unwrap_or(0.0);
            let total = ja + c.impulso;
            let energia = 0.5 * (total * total - ja * ja) / massa.max(1e-6);
            self.batendo.insert((a, b), (passo, total));
            let peso: f32 = c.pontos.iter().map(|p| p.1).sum();
            let soma: Vec3 = c.pontos.iter().map(|(p, j)| *p * *j).sum();
            let ponto = if peso > 0.0 {
                soma / peso
            } else {
                c.pontos.first().map_or(Vec3::ZERO, |p| p.0)
            };
            let def = |c: &CorpoId| -> Option<(&String, DeformacaoDef)> {
                let id = self.donos.get(c)?;
                let e = self.entes.get(id)?;
                let EntityKind::Modelo(m) = &w.defs.get(id)?.kind else {
                    return None;
                };
                let d = w.materiais.get(e.material).deformacao;
                (m.superficie == SuperficieModelo::Ligada
                    && (d.limite > 0.0 || !m.partes.is_empty()))
                .then_some((id, d))
            };
            // quem cede primeiro leva a energia: conta a resistência da peça (limite × espessura), não a dureza do
            // material, senão um muro de pedra absorveria a batida no lugar da lataria
            let mole = |d: &Option<(&String, DeformacaoDef)>| match d {
                Some((_, d)) if d.limite > 0.0 => (d.limite * d.espessura).max(1e-3).recip(),
                Some(_) => f32::MIN_POSITIVE,
                None => 0.0,
            };
            let (da, db) = (def(&a), def(&b));
            let (qa, qb) = (mole(&da), mole(&db));
            if qa + qb <= 0.0 {
                continue;
            }
            for (corpo, d, q, direcao) in [(a, da, qa, -normal), (b, db, qb, normal)] {
                if let Some((id, _)) = d {
                    saida.push(Golpe {
                        id: id.clone(),
                        corpo,
                        ponto,
                        direcao,
                        energia: energia * q / (qa + qb),
                        parte: q / (qa + qb),
                        massa: massa.max(1e-6),
                        impulsos: (ja, total),
                    });
                }
            }
        }
        saida
    }
}

impl RigidosExtension {
    /// Amassa quem bateu neste passo e ajusta os colisores.
    pub(in super::super) fn bater<G: SceneGame>(
        &mut self,
        w: &mut World<G>,
        choques: &[rigid::Choque],
    ) {
        let Some(est) = &mut self.estado else {
            return;
        };
        for g in est.golpes(w, choques) {
            if let Err(e) = self.esmagar(w, &g) {
                tracing::warn!("rigidos: batida em '{}': {e}", g.id);
            }
        }
    }

    /// Esmaga a face que bateu contra o que está à frente dela.
    fn esmagar<G: SceneGame>(&mut self, w: &mut World<G>, g: &Golpe) -> Result<(), String> {
        let a = self.alvo_da_superficie(w, &g.id)?;
        let est = self.estado.as_mut().ok_or("sem mundo rígido")?;
        let e = est.entes.get_mut(&g.id).ok_or("entidade sem corpo")?;
        let base = e.pose.matrix();
        let escala = e.pose.scale.abs().max_element().max(1e-3);
        let direcao = base.inverse().transform_vector3(g.direcao);
        let vazia = Superficie::nova(w.sim.step_index);
        let s = e.superficie.as_deref().unwrap_or(&vazia);
        let fora: Vec<Grupo> = s
            .partes
            .iter()
            .filter(|(_, p)| !p.estado.presente())
            .filter_map(|(n, _)| Some(a.mapa.grupo_do_no(a.modelo.no(n)?)))
            .collect();
        let Some(face) = Face::nova(s, &a.mapa, direcao, &fora) else {
            return Ok(());
        };
        let filtro = Filtro::sem(g.corpo);
        let alcance = RECUO_DO_RAIO + a.mapa.tamanho().max_element() * escala;
        let folgas: Vec<f32> = face
            .colunas
            .iter()
            .map(|c| {
                if !c.tem {
                    return f32::INFINITY;
                }
                let p = base.transform_point3(c.ponto) + g.direcao * RECUO_DO_RAIO;
                est.mundo
                    .raio(p, -g.direcao, alcance, &filtro)
                    .map_or(f32::INFINITY, |r| (r.distancia - RECUO_DO_RAIO) / escala)
            })
            .collect();
        let rodas: Vec<(Vec3, f32)> = a
            .def
            .veiculo
            .iter()
            .flat_map(|v| &v.rodas)
            .map(|r| (r.posicao, r.raio))
            .collect();
        let mut s = e.superficie.take().unwrap_or_else(|| Box::new(vazia));
        let mut r = s.esmagar(
            &a.mapa,
            &a.material.deformacao,
            &face,
            &folgas,
            &rodas,
            g.energia,
        );
        // o que esmagou a chapa conta inteiro no visual; na direção, só o que passou do piso
        let piso = a
            .def
            .veiculo
            .as_ref()
            .and_then(|v| v.dano)
            .map_or(0.0, |d| d.a_partir);
        if r.fundo > 0.0 {
            s.energia_mecanica += g.mecanica(piso.max(0.0));
        }
        let grupo = |n: &str| Some(a.mapa.grupo_do_no(a.modelo.no(n)?));
        let ponto = base.inverse().transform_point3(g.ponto);
        r.partes = s.atingir_partes(&a.mapa, &a.def.partes, grupo, ponto, r.raio, g.energia);
        s.fechar(&a.mapa, &a.material.deformacao, &a.def.partes);
        if !s.intacta() {
            e.superficie = Some(s);
        }
        self.contar_estrago(w, &g.id, r, (g.ponto, g.direcao, g.energia));
        Ok(())
    }

    /// Refaz o colisor pela chapa amassada, se ela andou o bastante desde a última vez. São poucos cascos de
    /// poucos pontos: cabe no próprio passo, sem tarefa.
    pub(in super::super) fn acompanhar<G: SceneGame>(
        &mut self,
        w: &World<G>,
        id: &str,
        def: &ModeloDef,
    ) {
        let (Some(m), Some(mapa)) = (
            self.modelos.achar(def).cloned(),
            self.modelos.achar_mapa(def).cloned(),
        ) else {
            return;
        };
        let Some(est) = &mut self.estado else {
            return;
        };
        let Some(e) = est.entes.get_mut(id) else {
            return;
        };
        let (Some(c), Some(s), Some(f)) = (e.corpo, e.superficie.as_deref_mut(), &def.fisica)
        else {
            return;
        };
        let maior = s
            .controle
            .iter()
            .map(|d| Vec3::from_array(d.map(f32::from)).length() * PASSO_CONTROLE)
            .fold(0.0, f32::max);
        if (maior - s.no_colisor).abs() < REFAZ_COLISOR {
            return;
        }
        // decompor uma malha de novo a cada batida custaria demais: só quem tem cascos prontos
        let prontos =
            f.forma == FormaColisor::Decomposto && !m.nos.iter().any(visual::No::e_colisor);
        if prontos || e.jogavel.is_some() {
            return;
        }
        let nos = super::nos_presentes(&m, &def.apenas, Some(s));
        let m = if nos.iter().all(|x| *x) {
            m
        } else {
            so_a_parte(&m, &nos).into()
        };
        let escala = e.pose.scale;
        let forma = formas::forma_do_modelo(&f.forma, &def.caminho, Some(&m), escala, e.tipo)
            .ok()
            .and_then(|(forma, centro)| {
                let centro = centro + f.centro * escala;
                Some((forma_amassada(forma, centro, escala, &mapa, s)?, centro))
            });
        let Some((forma, centro)) = forma else {
            return;
        };
        s.no_colisor = maior;
        if let Err(x) = est.mundo.trocar_forma(c, &forma, centro) {
            tracing::warn!(
                "rigidos: colisor amassado de '{id}' no passo {}: {x}",
                w.sim.step_index
            );
        }
    }
}
