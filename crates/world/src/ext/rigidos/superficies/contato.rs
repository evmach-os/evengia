//! Sujeira, água e lama por contato: partículas, chão sob roda e pé, chuva, outro objeto e tempo.
//!
//! **Massa.** Estas trocas só aparecem: não tiram nem devolvem partículas ao meio. Quem precisa da conta fechada
//! usa [`Superficie::trocar`].
//!
//! **Custo.** Cada passo olha no máximo [`COTA`] células contra as partículas, divididas entre os objetos
//! tocados; o que o tempo faz corre a cada [`CICLO`] passos, revezando por objeto. Um objeto limpo, parado e sem
//! contato só é sondado, em [`SONDA_CELULAS`] células, a cada [`SONDA`] passos.

use super::super::passo::Pisada;
use super::super::{Def, Ente, Estado, RigidosExtension, animacao, cenario};
use super::rastro::{self, NoChao};
use super::{Canal, CelulaSuperficie, Grupo, MapaSuperficie, Superficie};
use crate::scene::{EntityKind, ModeloDef, SceneGame, SuperficieModelo, TipoCorpo};
use crate::world::{World, WorldEvent};
use glam::{Mat4, Vec3};
use materials::{MaterialRegistry, SuperficieDef};
use rigid::{CorpoId, Filtro};
use sim_core::{MaterialId, Sim};
use std::collections::{BTreeMap, BTreeSet};
use visual::Modelo;

/// Células testadas contra partículas por passo, somados todos os objetos.
const COTA: usize = 320;
/// Passos entre duas passadas do tempo (secar, chuva, médias) num objeto.
const CICLO: u64 = 8;
/// Passos entre duas sondas de um objeto que nada toca: cinza e fumaça não empurram.
const SONDA: u64 = 64;
const SONDA_CELULAS: usize = 4;
/// Alcance da procura de partículas em volta de uma célula, m.
const ALCANCE: f32 = 0.25;
/// Até onde procurar grãos sob uma roda ou um pé apoiado neles, m: o apoio é uma célula inteira, que passa do
/// topo dos grãos quando a camada é rasa.
const SOB_O_APOIO: f32 = 0.3;
/// Umidade a partir da qual terra e areia grudam como lama.
const ENCHARCADA: f32 = 0.4;
/// Chuva forte, mm/h: molha um objeto exposto em uns 10 s.
const CHUVA_FORTE: f32 = 20.0;
/// Altura livre acima de um objeto para a chuva chegar nele, m.
const CEU: f32 = 40.0;

/// O que encosta numa célula.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in super::super) struct Toque {
    pub(in super::super) def: SuperficieDef,
    /// Granular encharcado, 0..1.
    pub(super) umidade: f32,
    /// Velocidade contra a superfície, m/s.
    pub(super) rapidez: f32,
    /// Veio de uma partícula: o chão é ela.
    pub(super) solto: bool,
}

/// Fração do caminho andada em `x` constantes de tempo, sem `exp` (igual em toda máquina).
fn fracao(x: f32) -> f32 {
    x / (1.0 + x)
}

fn sobe(c: &mut u8, alvo: f32, f: f32) {
    let falta = alvo.clamp(0.0, 1.0) * 255.0 - f32::from(*c);
    if falta >= 1.0 {
        *c += (falta * f).ceil().min(falta) as u8;
    }
}

fn desce(c: &mut u8, inteiras: f32) {
    *c = (f32::from(*c) - inteiras).max(0.0) as u8;
}

/// De 0 a 1, diferente a cada passo e bem espalhado (razão áurea).
fn sorte(passo: u64) -> f32 {
    (passo as u32).wrapping_mul(0x9E37_79B9) as f32 / 4_294_967_296.0
}

/// Unidades inteiras a tirar neste passo. Na soma dos passos dá o valor certo: arredondar sempre para cima fazia
/// a roda devagar, ou em passos curtos, limpar várias vezes mais depressa.
fn inteiro(unidades: f32, sorte: f32) -> f32 {
    (unidades + sorte).floor()
}

/// Lama que a sola larga por metro: a grossa fica quase toda nos primeiros passos, a fina demora.
fn solta_da_sola(lama: u8) -> f32 {
    3.0 + 0.12 * f32::from(lama)
}

/// Suja e lava uma célula de quem `segura`, em `dt` segundos de contato.
pub(super) fn tocar(c: &mut CelulaSuperficie, segura: f32, t: &Toque, dt: f32, sorte: f32) {
    use Canal::*;
    let pega = 0.4 + 0.6 * segura.clamp(0.0, 1.0);
    if t.def.lava > 0.0 {
        // água parada solta devagar; corrente e movimento soltam depressa
        let tira = 255.0 * t.def.lava * dt * (0.4 + t.rapidez.min(6.0) * 0.5);
        for (canal, k) in [
            (Lama, 1.0),
            (Poeira, 1.5),
            (Fuligem, 0.4),
            (Neve, 2.0),
            (Extra, 0.6),
        ] {
            if t.def.suja.is_none_or(|s| s.canal != canal) {
                desce(&mut c.canais[canal as usize], inteiro(tira * k, sorte));
            }
        }
    }
    let Some(s) = t.def.suja else {
        return;
    };
    let canal = if s.canal == Poeira && t.umidade >= ENCHARCADA {
        Lama
    } else {
        s.canal
    };
    let alvo = if canal == Molhado {
        1.0
    } else {
        s.adere * pega
    };
    sobe(&mut c.canais[canal as usize], alvo, fracao(dt / 0.12));
    match canal {
        // lama fresca vem molhada
        Lama => {
            sobe(&mut c.canais[Molhado as usize], 0.8, fracao(dt / 0.12));
            c.cor_lama = if s.cor == [0.0; 3] {
                super::LAMA
            } else {
                em_bytes(s.cor)
            };
        }
        Extra => c.cor = em_bytes(s.cor),
        _ => {}
    }
}

fn em_bytes(cor: [f32; 3]) -> [u8; 3] {
    cor.map(|x| (x.clamp(0.0, 1.0) * 255.0).round() as u8)
}

/// Partícula encostada num ponto, a de superfície mais perto.
pub(in super::super) fn particula_em(
    sim: &Sim,
    mats: &MaterialRegistry,
    p: Vec3,
    v: Vec3,
    folga: f32,
) -> Option<Toque> {
    let q = &sim.particles;
    let mut melhor: Option<(f32, usize)> = None;
    for i in sim.neighbors_within(p, ALCANCE + folga) {
        let k = i as usize;
        let d = q.pos[k].distance(p) - q.radius[k];
        let def = &mats.get(q.material[k]).superficie;
        let conta = def.suja.is_some() || def.lava > 0.0;
        // entre quatro grãos encostados na chapa sobra um vão de até uns três quartos do raio
        let folga = folga + q.radius[k] * 0.8;
        if conta && d <= folga && melhor.is_none_or(|(m, _)| d < m) {
            melhor = Some((d, k));
        }
    }
    let (_, k) = melhor?;
    Some(Toque {
        def: mats.get(q.material[k]).superficie,
        umidade: q.moisture[k],
        rapidez: (q.vel[k] - v).length(),
        solto: true,
    })
}

/// Material do chão fixo ou da entidade em que algo se apoia.
fn material_do_apoio(
    sim: &Sim,
    cena: &cenario::Cenario,
    dono: Option<MaterialId>,
    c: CorpoId,
) -> Option<MaterialId> {
    dono.or_else(|| {
        let k = cena.fixo(c)?;
        sim.colliders
            .iter()
            .find(|x| cenario::chave(x) == k)
            .map(|x| x.material)
    })
}

/// Número estável de 0,5 a 1 por célula: o respingo não sai uniforme.
fn grao(k: usize) -> f32 {
    0.5 + ((k as u32).wrapping_mul(2_654_435_761) >> 24) as f32 / 510.0
}

impl Superficie {
    /// Unidades inteiras de um processo lento; a sobra fica para a próxima vez.
    fn inteiras(&mut self, k: usize, unidades: f32) -> u8 {
        let x = self.relogio[k] + unidades.clamp(0.0, 255.0);
        self.relogio[k] = x.fract();
        x.floor().min(255.0) as u8
    }

    /// O que o tempo faz em `dt` segundos: seca, derrete e solta a lama seca.
    pub(super) fn envelhecer(&mut self, seca_em_s: f32, calor: f32, rapidez: f32, dt: f32) {
        use Canal::*;
        if self.celulas.is_empty() {
            return;
        }
        let vento = 1.0 + rapidez.min(30.0) * 0.1;
        let ar = (0.3 + calor / 25.0).clamp(0.1, 4.0) * vento;
        let seca = self.inteiras(0, 255.0 * dt * ar / seca_em_s.max(1.0));
        // lama seca cai sozinha aos poucos; com o objeto andando, mais
        let solta = self.inteiras(1, 255.0 * dt * vento / (seca_em_s.max(1.0) * 20.0));
        let derrete = self.inteiras(2, 255.0 * dt * calor.max(0.0) / 600.0);
        if seca == 0 && solta == 0 && derrete == 0 {
            return;
        }
        // só copia a lista (o quadro pode estar com ela) quando algo muda de fato
        let muda = |c: &CelulaSuperficie| {
            c.canais[Molhado as usize] > 0 && seca > 0
                || c.canais[Lama as usize] > 0 && c.canais[Molhado as usize] == 0 && solta > 0
                || c.canais[Neve as usize] > 0 && derrete > 0
        };
        if self.celulas.iter().any(muda) {
            for c in std::sync::Arc::make_mut(&mut self.celulas) {
                let k = &mut c.canais;
                if k[Molhado as usize] > 0 {
                    k[Molhado as usize] = k[Molhado as usize].saturating_sub(seca);
                } else {
                    k[Lama as usize] = k[Lama as usize].saturating_sub(solta);
                }
                let agua = k[Neve as usize].min(derrete);
                k[Neve as usize] -= agua;
                k[Molhado as usize] = k[Molhado as usize].saturating_add(agua);
            }
            self.revisao_celulas = self.revisao_celulas.wrapping_add(1);
        }
    }

    /// Quanto da aderência sobra num pneu com o que está grudado nele, 0,5..1.
    pub(in super::super) fn aderencia_da_roda(&self, mapa: &MapaSuperficie, g: Grupo) -> f32 {
        if self.celulas.is_empty() {
            return 1.0;
        }
        let m = |c| self.media_do_grupo(mapa, g, c);
        let perde = 0.3 * m(Canal::Lama) + 0.25 * m(Canal::Neve) + 0.05 * m(Canal::Molhado);
        (1.0 - perde).clamp(0.5, 1.0)
    }

    /// Média de um canal só nas células de um grupo, 0..1.
    pub(in super::super) fn media_do_grupo(
        &self,
        mapa: &MapaSuperficie,
        g: Grupo,
        c: Canal,
    ) -> f32 {
        if self.celulas.is_empty() {
            return 0.0;
        }
        let (a, b) = mapa.faixa(g);
        let soma: u32 = self.celulas[a..b]
            .iter()
            .map(|x| u32::from(x.canais[c as usize]))
            .sum();
        soma as f32 / ((b - a).max(1) as f32 * 255.0)
    }
}

/// Pose de cada grupo de células no mundo.
struct Poses {
    base: Mat4,
    grupos: Vec<Mat4>,
}

impl Poses {
    fn de(e: &Ente, d: &Def<'_>, m: &Modelo, mapa: &MapaSuperficie, d2: bool) -> Self {
        let base = e.pose.matrix();
        let mexe = e.animador.is_some() || e.veiculo.is_some();
        let grupos = if mexe && mapa.celulas.iter().any(|c| c.grupo != 0) {
            let agora = animacao::globais(m, &e.pose_dos_nos(d, m, d2));
            let repouso = animacao::globais(m, &visual::PoseLocal::repouso(m));
            agora
                .iter()
                .zip(&repouso)
                .map(|(a, r)| base * *a * r.inverse())
                .collect()
        } else {
            Vec::new()
        };
        Self { base, grupos }
    }

    fn do_grupo(&self, g: Grupo) -> &Mat4 {
        usize::from(g)
            .checked_sub(1)
            .and_then(|k| self.grupos.get(k))
            .unwrap_or(&self.base)
    }
}

/// O modelo guarda sujeira por contato: só o que se move, para o cenário grande não custar um mapa.
pub(in super::super) fn suja_por_contato(def: &ModeloDef, tipo: TipoCorpo) -> bool {
    def.superficie != SuperficieModelo::Desligada
        && (tipo != TipoCorpo::Estatico || def.personagem.is_some() || def.veiculo.is_some())
}

/// O que há para fazer com um objeto neste passo.
#[derive(Default)]
struct Tarefa {
    tocado: bool,
    roda: bool,
    pe: bool,
    pisa: bool,
    sonda: bool,
    tempo: bool,
}

impl Tarefa {
    fn alguma(&self) -> bool {
        self.tocado || self.roda || self.pe || self.pisa || self.sonda || self.tempo
    }
}

impl RigidosExtension {
    /// Trocas de um passo de `dt` segundos. Corre depois do passo rígido, com as poses novas e as `pisadas` dele.
    pub(in super::super) fn trocar_por_contato<G: SceneGame>(
        &mut self,
        w: &mut World<G>,
        dt: f32,
        pisadas: &BTreeMap<String, Vec<Pisada>>,
    ) {
        let passo = w.sim.step_index;
        let d2 = w.sim.config.dim == sim_core::Dim::D2;
        let tem_particulas = w.sim.particles.alive_count() > 0;
        let Self {
            estado: Some(est),
            modelos,
            ..
        } = self
        else {
            return;
        };
        let materiais_dos_donos = |est: &Estado, c: CorpoId| {
            let id = est.donos.get(&c)?;
            Some(est.entes.get(id)?.material)
        };
        let tocados: BTreeSet<CorpoId> = w
            .sim
            .impulsos
            .iter()
            .filter(|i| i.contatos > 0 || i.submerso > 0.0)
            .map(|i| CorpoId(i.chave))
            .collect();
        let cota = (COTA / tocados.len().max(1)).max(SONDA_CELULAS);
        let mut avisar: Vec<(String, [f32; 7])> = Vec::new();
        let mut sair: Vec<WorldEvent> = Vec::new();
        {
            let Estado { rastros, entes, .. } = &mut *est;
            rastros.retain(|id, _| entes.contains_key(id));
        }
        let ids: Vec<String> = est.entes.keys().cloned().collect();
        let sorte = sorte(passo);
        for (k, id) in ids.iter().enumerate() {
            let vez = passo.wrapping_add(k as u64);
            let Some(e) = est.entes.get(id) else {
                continue;
            };
            if e.suspenso {
                continue;
            }
            let anda = e.velocidade.length();
            let mut t = Tarefa {
                tocado: e.corpo.is_some_and(|c| tocados.contains(&c)),
                roda: vez.is_multiple_of(2) && e.veiculo.is_some() && anda > 0.3,
                pe: vez.is_multiple_of(4)
                    && anda > 0.2
                    && e.jogavel.as_ref().is_some_and(|j| j.p.no_chao),
                pisa: pisadas.contains_key(id),
                sonda: tem_particulas && vez.is_multiple_of(SONDA),
                tempo: vez.is_multiple_of(CICLO),
            };
            if !t.alguma() {
                continue;
            }
            let Some(EntityKind::Modelo(def)) = w.defs.get(id).map(|d| &d.kind) else {
                continue;
            };
            if !suja_por_contato(def, e.tipo) {
                continue;
            }
            // a chuva é a mesma para o objeto todo; só pergunta quem está na vez
            let ar = t.tempo.then(|| w.climate.sample(e.pose.translation));
            let chove = ar
                .as_ref()
                .filter(|a| a.precipitacao > 0.05)
                .map(|a| (a.precipitacao / CHUVA_FORTE).min(2.0))
                .filter(|_| {
                    let filtro = e.corpo.map_or_else(Filtro::default, Filtro::sem);
                    let topo = e.pose.translation + Vec3::Y * 0.5;
                    est.mundo.raio(topo, Vec3::Y, CEU, &filtro).is_none()
                });
            t.tempo = e.superficie.is_some() || chove.is_some();
            t.tempo &= ar.is_some();
            if !t.alguma() {
                continue;
            }
            let (Some(m), Some(mapa)) = (modelos.achar(def).cloned(), modelos.mapa(def)) else {
                continue;
            };
            let n = mapa.celulas.len();
            if n == 0 {
                continue;
            }
            let material = e.material;
            let segura = w.materiais.get(material).superficie.segura;
            // chão de cada roda e do pé, antes de emprestar a entidade para mexer
            let chao = |c: Option<CorpoId>, p: Vec3, alcance: f32| -> Option<Toque> {
                let nos_graos = c.is_some_and(|c| est.cenario.de_particulas(c));
                let alcance = if nos_graos { SOB_O_APOIO } else { alcance };
                let v = particula_em(&w.sim, &w.materiais, p, Vec3::ZERO, alcance);
                v.or_else(|| {
                    let c = c?;
                    let mat =
                        material_do_apoio(&w.sim, &est.cenario, materiais_dos_donos(&*est, c), c)?;
                    Some(Toque {
                        def: w.materiais.get(mat).superficie,
                        umidade: 0.0,
                        rapidez: anda,
                        solto: false,
                    })
                })
            };
            let mut rodas: Vec<(Grupo, Option<Toque>)> = Vec::new();
            let mut marcas: Vec<NoChao<'_>> = Vec::new();
            let mut alvos: Vec<String> = Vec::new();
            if t.roda
                && let (Some(v), Some(dv)) = (&e.veiculo, &def.veiculo)
            {
                let pares = dv.rodas.iter().zip(&v.rodas).enumerate();
                for (indice, (r, s)) in pares.filter(|(_, (_, s))| s.no_chao) {
                    if let Some(no) = r.no.as_deref().and_then(|n| m.no(n)) {
                        let grupo = mapa.grupo_do_no(no);
                        let t = chao(s.apoio, s.contato, 0.12);
                        marcas.push(NoChao {
                            indice,
                            nome: r.no.as_deref().unwrap_or_default(),
                            grupo,
                            contato: s.contato,
                            normal: s.normal,
                            raio: r.raio * e.pose.scale.y.abs(),
                            na_sujeira: t.is_some_and(|t| t.solto),
                        });
                        alvos.push(rastro::alvo(est, s.apoio));
                        rodas.push((grupo, t));
                    }
                }
            }
            let pe = (t.pe).then(|| {
                let apoio = e.jogavel.as_ref().and_then(|j| j.p.apoio);
                chao(apoio, e.pose.translation, 0.15)
            });
            // no chão solto a marca é o próprio buraco
            let marcam: Vec<(Pisada, String, Vec3)> = pisadas
                .get(id)
                .into_iter()
                .flatten()
                .filter_map(|p| {
                    let j = e.jogavel.as_ref()?;
                    let livre = chao(j.p.apoio, p.pos, 0.15).is_none_or(|t| !t.solto);
                    livre.then(|| (*p, rastro::alvo(est, j.p.apoio), j.p.normal))
                })
                .collect();

            let Some(e) = est.entes.get_mut(id) else {
                continue;
            };
            let d = Def::de(&w.defs[id].kind);
            let sup = e.superficie.take();
            let mut s = sup.unwrap_or_else(|| Box::new(Superficie::nova(passo)));
            // partículas
            if t.tocado || t.sonda {
                let quantas = if t.tocado {
                    cota.min(n)
                } else {
                    SONDA_CELULAS.min(n)
                };
                let voltas = n.div_ceil(quantas) as f32;
                let dt_celula = if t.tocado {
                    (dt * voltas).min(0.25)
                } else {
                    0.1
                };
                let inicio = (passo as usize).wrapping_mul(quantas) % n;
                let poses = d.as_ref().map(|d| Poses::de(e, d, &m, &mapa, d2));
                if let Some(poses) = poses {
                    let folga =
                        mapa.grade.passo.min_element() * 0.5 * e.pose.scale.abs().max_element();
                    let folga = folga.clamp(0.02, 0.15);
                    for a in 0..quantas {
                        let i = (inicio + a) % n;
                        let c = &mapa.celulas[i];
                        let p = poses.do_grupo(c.grupo).transform_point3(c.centro);
                        let v = e.velocidade + e.angular.cross(p - e.pose.translation);
                        if let Some(t) = particula_em(&w.sim, &w.materiais, p, v, folga) {
                            tocar(&mut s.celulas_mut(&mapa)[i], segura, &t, dt_celula, sorte);
                        }
                    }
                }
            }
            let no_chao =
                |s: &mut Superficie, i: usize, t: &Option<Toque>, andou: f32, pe: bool| {
                    // o contato com o chão conta por metro rodado
                    match t {
                        Some(t) if t.def.suja.is_some() || t.def.lava > 0.0 => {
                            tocar(
                                &mut s.celulas_mut(&mapa)[i],
                                segura.max(0.6),
                                t,
                                andou * 0.1,
                                sorte,
                            );
                        }
                        _ if !s.celulas.is_empty() => {
                            let c = s.celulas[i].canais;
                            if c[Canal::Lama as usize] > 0 || c[Canal::Molhado as usize] > 0 {
                                let c = &mut s.celulas_mut(&mapa)[i].canais;
                                let lama = c[Canal::Lama as usize];
                                let tira = if pe {
                                    solta_da_sola(lama)
                                } else {
                                    255.0 / 60.0
                                };
                                desce(&mut c[Canal::Lama as usize], inteiro(tira * andou, sorte));
                                desce(
                                    &mut c[Canal::Molhado as usize],
                                    inteiro(255.0 * andou / 25.0, sorte),
                                );
                            }
                        }
                        _ => {}
                    }
                };
            for (g, t) in &rodas {
                let (a, b) = mapa.faixa(*g);
                // terra seca em pneu molhado vira lama
                let agua = s.media_do_grupo(&mapa, *g, Canal::Molhado);
                let t = t.map(|t| Toque {
                    umidade: t.umidade.max(agua),
                    ..t
                });
                for i in a..b {
                    no_chao(&mut s, i, &t, anda * dt * 2.0, false);
                }
            }
            if let Some(t) = &pe {
                let limite = m.limites.min.y + 0.07 * (m.limites.max.y - m.limites.min.y);
                for i in 0..n {
                    if mapa.celulas[i].centro.y <= limite {
                        no_chao(&mut s, i, t, anda * dt * 4.0, true);
                    }
                }
            }
            if !rodas.is_empty() && !s.celulas.is_empty() && anda > 2.0 {
                respingar(&mut s, &mapa, &rodas, anda, dt * 2.0);
            }
            if let (true, Some(ar)) = (t.tempo, &ar) {
                let passou = dt * CICLO as f32;
                if let Some(forca) = chove {
                    let lava = w.materiais.get(w.materiais.id("agua")).superficie.lava;
                    let base = e.pose.matrix();
                    // garoa junta até fechar uma unidade
                    let golpe = s.inteiras(3, 255.0 * forca * lava * passou / 45.0);
                    let celulas = s.celulas_mut(&mapa);
                    for (i, c) in mapa.celulas.iter().enumerate() {
                        let cima = base.transform_vector3(c.normal).normalize_or_zero().y;
                        // a de lado leva o que escorre
                        let exposta = (0.35 + 0.65 * cima).max(0.0);
                        if exposta <= 0.0 {
                            continue;
                        }
                        let k = &mut celulas[i].canais;
                        let f = fracao(forca * exposta * passou / 5.0);
                        sobe(&mut k[Canal::Molhado as usize], (forca * 3.0).min(1.0), f);
                        let tira = (f32::from(golpe) * exposta).ceil();
                        for x in [Canal::Lama, Canal::Poeira, Canal::Extra, Canal::Fuligem] {
                            desce(&mut k[x as usize], tira);
                        }
                    }
                } else {
                    let seca = w.materiais.get(material).superficie.seca_em_s;
                    let umido = 1.2 - ar.umidade_relativa.clamp(0.0, 1.0);
                    s.envelhecer(seca, ar.temperatura * umido, anda, passou);
                }
                let antes = s.medias;
                s.enxugar();
                s.fechar(&mapa, &w.materiais.get(material).deformacao, &def.partes);
                avisar.push((id.clone(), antes));
            }
            if t.roda && (!s.celulas.is_empty() || est.rastros.contains_key(id)) {
                let r = est.rastros.entry(id.clone()).or_default();
                r.pneus(id, &s, &mapa, &marcas, &alvos, anda, &mut sair);
            }
            if !marcam.is_empty()
                && !s.celulas.is_empty()
                && let Some(sola) = na_sola(&s, &mapa, &m)
            {
                let marcas = marcam.iter();
                sair.extend(marcas.map(|(p, alvo, n)| rastro::pegada(id, alvo, p, *n, sola)));
            }
            if !s.intacta() {
                e.superficie = Some(s);
            }
        }
        for ev in sair {
            w.emit(ev);
        }
        for (id, antes) in avisar {
            self.avisar_sujeira(w, &id, antes);
        }
    }
}

/// O que mais cobre a sola: canal, quanto e a cor do canal extra.
fn na_sola(s: &Superficie, mapa: &MapaSuperficie, m: &Modelo) -> Option<(Canal, f32, [u8; 3])> {
    let limite = m.limites.min.y + 0.07 * (m.limites.max.y - m.limites.min.y);
    let sola = || {
        s.celulas
            .iter()
            .zip(&mapa.celulas)
            .filter(|(_, c)| c.centro.y <= limite)
            .map(|(x, _)| x)
    };
    let n = sola().count().max(1) as f32;
    rastro::ORDEM.into_iter().find_map(|c| {
        let soma: f32 = sola().map(|x| f32::from(x.canais[c as usize])).sum();
        let media = soma / (n * 255.0);
        let cor = sola().map(|x| x.cor).max().unwrap_or_default();
        (media > rastro::MARCA).then_some((c, media, cor))
    })
}

/// A roda suja joga lama e água na carroceria perto dela, mais para trás.
fn respingar(
    s: &mut Superficie,
    mapa: &MapaSuperficie,
    rodas: &[(Grupo, Option<Toque>)],
    rapidez: f32,
    dt: f32,
) {
    const RAIO: f32 = 1.1;
    let forca = (rapidez / 15.0).min(1.0);
    for (g, _) in rodas {
        let lama = s.media_do_grupo(mapa, *g, Canal::Lama);
        let agua = s.media_do_grupo(mapa, *g, Canal::Molhado);
        let (a, b) = mapa.faixa(*g);
        if lama.max(agua) < 0.15 || a == b {
            continue;
        }
        let centro = mapa.celulas[a..b].iter().map(|c| c.centro).sum::<Vec3>() / (b - a) as f32;
        let tom = s.celulas[a..b]
            .iter()
            .max_by_key(|c| c.canais[Canal::Lama as usize])
            .map_or(super::LAMA, |c| c.cor_lama);
        let (x, y) = mapa.faixa(0);
        for i in x..y {
            let v = mapa.celulas[i].centro - centro;
            let perto = 1.0 - v.length() / RAIO;
            if perto <= 0.0 || v.y > 0.6 {
                continue;
            }
            // a frente do modelo é -Z
            let lado = if v.z > 0.0 { 1.0 } else { 0.35 };
            let peso = perto * lado * grao(i) * forca;
            let f = fracao(dt * forca / 0.8);
            let celula = &mut s.celulas_mut(mapa)[i];
            if lama >= 0.15 {
                celula.cor_lama = tom;
            }
            let c = &mut celula.canais;
            if lama >= 0.15 {
                sobe(&mut c[Canal::Lama as usize], lama * peso * 1.4, f);
            }
            sobe(&mut c[Canal::Molhado as usize], agua * peso * 1.4, f);
        }
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    /// O que sai por metro não depende da velocidade nem do tamanho do passo.
    #[test]
    fn a_sola_marca_forte_e_vai_sumindo() {
        // passadas de 0,7 m a 1,4 e a 5 m/s, com o pé contado a cada 4 passos de 1/120 s
        for rapidez in [1.4f32, 5.0] {
            let metros = rapidez * 4.0 / 120.0;
            let (mut c, mut andou, mut k) = (170u8, 0.0, 0u64);
            let mut em = |ate: f32| {
                while andou < ate {
                    let tira = solta_da_sola(c);
                    desce(&mut c, inteiro(tira * metros, sorte(900 + k * 4)));
                    andou += metros;
                    k += 1;
                }
                c
            };
            let (a, b, z) = (em(0.7), em(7.0), em(21.0));
            assert!((145..=165).contains(&a), "um passo a {rapidez} m/s: {a}");
            assert!((45..=75).contains(&b), "dez passos a {rapidez} m/s: {b}");
            assert!(z <= 12, "trinta passos a {rapidez} m/s: {z}");
        }
    }

    #[test]
    fn limpa_por_metro_e_nao_por_passo() {
        // 30 m, em passos de 1 m, 10 cm e 1 cm, e com a roda contada a cada 1 ou 2 passos
        for (passos, metros) in [(30u64, 1.0f32), (300, 0.1), (3000, 0.01)] {
            for salto in [1, 2] {
                let mut c = 255u8;
                for k in 0..passos {
                    desce(
                        &mut c,
                        inteiro(255.0 * metros / 60.0, sorte(900 + k * salto)),
                    );
                }
                assert!(
                    (125..=130).contains(&c),
                    "{passos} passos de {metros} m: {c}"
                );
            }
        }
    }
}
