//! Clarão, cápsula, rastro, faísca, pó, estilhaço, marcas e sangue, a partir dos acontecimentos.
//!
//! O que voa em bando sai dos emissores da cena (uma rajada por acontecimento, sem estado na CPU). Cápsula e
//! rastro são modelos pequenos feitos aqui. As marcas ficam com [`crate::marcas`].

use super::guardadas::{IMPACTOS, VidroGuardado};
use super::respingo::Respingos;
use super::{Acontecimento, RegrasVisuais, VisaoNaMao};
use crate::extract::raio::acerto_nos_modelos;
use crate::extract::{ExtractCache, NaMao, Sangue, capim_em};
use crate::hibridos::{EmissorCena, FormaLuz, LuzCena, ModeloCena, SpriteCena};
use crate::marcas::{Marca, TipoMarca, semente_do_lugar};
use crate::pose::{CameraPose, Projection};
use crate::scene::RenderScene;
use glam::{Mat4, Quat, Vec2, Vec3, Vec4};
use sim_core::Aabb;
use std::sync::{Arc, OnceLock};
use visual::{Malha, MaterialVisual, Modelo, NivelMalha, No, Parte, Textura};
use world::quadro::{EntidadeQuadro, QuadroMundo, QuadroPar};
use world::scene::{EmissorDef, TipoCorpo};

/// Duração do clarão, s.
const CLARAO_S: f64 = 0.05;
/// Distância dos olhos em que o clarão da própria arma é posto, m (ver [`na_tela`]).
const PERTO: f32 = 0.14;
/// Velocidade do rastro na tela, m/s, e o comprimento, m.
const RASTRO_V: f32 = 260.0;
const RASTRO_M: f32 = 2.6;
/// Alcance do rastro de um tiro que não acertou nada, m.
const RASTRO_LIVRE: f32 = 60.0;
/// Cápsulas no chão ao mesmo tempo, e quanto cada uma fica, s.
const CAPSULAS: usize = 24;
const CAPSULA_S: f64 = 6.0;
/// Vidros marcados ao mesmo tempo, e quanto cada marca fica, s.
const VIDROS: usize = 32;
const VIDRO_S: f64 = 120.0;
/// Rajadas vivas ao mesmo tempo (as mais novas ganham).
const RAJADAS: usize = 48;
/// Até onde o sangue alcança a superfície atrás do alvo, m.
const RESPINGO_M: f32 = 2.0;
/// Da morte até a poça começar, s: o corpo ainda cai.
const POCA_APOS_S: f64 = 1.1;
/// Quem tem uma destas etiquetas não sangra.
const SEM_SANGUE: [&str; 7] = [
    "sem_sangue",
    "robo",
    "robô",
    "maquina",
    "máquina",
    "drone",
    "torreta",
];

/// O quadro visto pelos efeitos.
pub(super) struct Momento<'a> {
    pub par: &'a QuadroPar,
    pub pose: &'a CameraPose,
    /// Instante simulado na tela, s.
    pub agora: f64,
    pub regras: &'a RegrasVisuais,
    pub sangue: Sangue,
    /// Quem pisa e bate levanta gotas, lama, areia e poeira.
    pub respingos: bool,
    /// Quem é visto por dentro, com mãos na tela.
    pub jogador: Option<&'a str>,
    pub na_mao: Option<&'a NaMao>,
    pub visao: Option<&'a VisaoNaMao>,
}

#[derive(Debug)]
struct Rajada {
    def: Arc<EmissorDef>,
    lugar: Vec3,
    gira: Quat,
    nasceu: f64,
    dura: f64,
    chave: u64,
}

#[derive(Debug)]
struct Clarao {
    /// Nó da arma na mão; `None` = `lugar`, no mundo.
    no: Option<String>,
    lugar: Vec3,
    nasceu: f64,
    giro: f32,
}

#[derive(Debug)]
struct Capsula {
    lugar: Vec3,
    vel: Vec3,
    gira: Quat,
    /// Eixo e velocidade do giro, rad/s.
    roda: Vec3,
    chao: f32,
    /// Sai da arma neste instante.
    sai: f64,
    parada: bool,
    chave: u64,
}

#[derive(Debug)]
struct Rastro {
    de: Vec3,
    dir: Vec3,
    alcance: f32,
    nasceu: f64,
    chave: u64,
}

#[derive(Debug)]
struct Vidro {
    lugar: Vec3,
    normal: Vec3,
    giro: f32,
    raio: f32,
    nasceu: f64,
    /// Veio de um save: só fica se o vidro ainda estiver ali.
    conferir: bool,
}

/// Tiro à espera de saber onde bateu.
#[derive(Debug)]
struct Tiro {
    de: String,
    tempo: f64,
    boca: Vec3,
    dir: Vec3,
    acertou: bool,
}

#[derive(Debug, Default)]
pub(super) struct Efeitos {
    rajadas: Vec<Rajada>,
    claroes: Vec<Clarao>,
    capsulas: Vec<Capsula>,
    rastros: Vec<Rastro>,
    vidros: Vec<Vidro>,
    /// O que salta do chão e das coisas.
    respingos: Respingos,
    /// (instante, quem morreu)
    pocas: Vec<(f64, String)>,
    ultimo: Option<f64>,
    conta: u64,
}

/// Número de 0 a 1 que só depende de `n`.
pub(super) fn sorteio(n: u64) -> f32 {
    let mut x = n.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    x ^= x >> 31;
    x = x.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x ^= x >> 29;
    (x >> 40) as f32 / (1u64 << 24) as f32
}

fn tangente_do_campo(p: &Projection) -> f32 {
    // o segundo termo da diagonal é 1 / tan(campo / 2)
    1.0 / p.matrix(1.0).y_axis.y.abs().max(1e-4)
}

/// Um ponto no referencial da câmera, visto com o campo de visão das mãos, no lugar do mundo em que a
/// câmera do jogo o mostra no mesmo pixel. Devolve também quanto o tamanho muda.
fn na_tela(p: Vec3, campo: f32, pose: &CameraPose) -> (Vec3, f32) {
    let k = tangente_do_campo(&pose.projection) / (campo * 0.5).tan().max(1e-4);
    (Vec3::new(p.x * k, p.y * k, p.z), k)
}

fn no_mundo(p: Vec3, pose: &CameraPose) -> Vec3 {
    pose.position + pose.rotation * p
}

/// Gira +Y para `d`.
fn para(d: Vec3) -> Quat {
    Quat::from_rotation_arc(Vec3::Y, d.normalize_or(Vec3::Y))
}

fn liquido(material: &str) -> bool {
    let n = material.to_lowercase();
    ["agua", "água", "oleo", "óleo", "lama", "water"]
        .iter()
        .any(|x| n.contains(x))
}

/// Terra solta: o tiro levanta mais do que fura.
fn solto(material: &str) -> bool {
    let n = material.to_lowercase();
    ["terra", "areia", "solo", "grama", "neve", "cinza", "folha"]
        .iter()
        .any(|x| n.contains(x))
}

/// Cor linear do pó que o material solta.
fn po_de(material: &str) -> Vec3 {
    let n = material.to_lowercase();
    let tem = |v: &[&str]| v.iter().any(|x| n.contains(x));
    if tem(&["tijolo", "telha", "ceramica", "barro"]) {
        Vec3::new(0.42, 0.17, 0.10)
    } else if tem(&["madeira", "pinho", "carvalho", "tabua", "bambu", "tronco"]) {
        Vec3::new(0.46, 0.30, 0.16)
    } else if tem(&["areia"]) {
        Vec3::new(0.55, 0.43, 0.27)
    } else if tem(&["terra", "solo", "grama", "folha"]) {
        Vec3::new(0.16, 0.10, 0.06)
    } else if tem(&["neve", "gelo", "gesso"]) {
        Vec3::splat(0.75)
    } else {
        Vec3::new(0.42, 0.40, 0.37)
    }
}

fn sangra(q: &QuadroMundo, id: &str) -> bool {
    let de_carne = |e: &EntidadeQuadro| {
        // personagem sem material declarado é gente; de ferro ou madeira, não sangra
        let de_gente = |m: &str| m.is_empty() || TipoMarca::de_impacto(m) == TipoMarca::Respingo;
        let corpo = e.articulado.is_some()
            || e.modelo
                .as_ref()
                .is_some_and(|m| m.personagem.is_some() && de_gente(&m.material));
        corpo
            && !e
                .tags
                .iter()
                .any(|t| SEM_SANGUE.contains(&t.to_lowercase().as_str()))
    };
    q.entidade(id).is_some_and(|(e, _)| de_carne(e))
}

/// Meio de um corpo com pele: a média dos nós. Deitado, a origem da entidade fica nos pés.
fn meio_do_corpo(q: &QuadroMundo, id: &str) -> Option<Vec3> {
    let i = q.entidades.indice(id)?;
    let m = q.modelos.iter().find(|m| m.entidade == i);
    let nos = m.map_or(&[][..], |m| m.nos.de(&q.matrizes));
    let Some(m) = m.filter(|_| !nos.is_empty()) else {
        return q.posicao(id);
    };
    let soma: Vec3 = nos.iter().map(|n| n.w_axis.truncate()).sum();
    Some(m.pose.matrix().transform_point3(soma / nos.len() as f32))
}

/// Rumo das tábuas na face atingida, no mundo: o mesmo eixo em que `modelo.wgsl` as desenha.
fn sentido_da_tabua(q: &QuadroMundo, ponto: Vec3, normal: Vec3) -> Vec3 {
    let gira = acerto_nos_modelos(q, ponto + normal * 0.05, -normal, 0.15, "")
        .and_then(|a| q.estados.get(a.entidade as usize))
        .map_or(Quat::IDENTITY, |e| e.pose.rotation);
    let n = (gira.inverse() * normal).abs();
    let eixo = if n.x > n.y && n.x > n.z {
        Vec3::Z
    } else {
        Vec3::X
    };
    gira * eixo
}

/// Há telhado, copa ou laje por cima deste ponto: a chuva não chega ali.
pub(super) fn ha_teto(q: &QuadroMundo, ponto: Vec3) -> bool {
    tocar(q, ponto + Vec3::Y * 0.4, Vec3::Y, 14.0, "").is_some()
}

/// Ainda há parede, chão ou objeto encostado neste ponto.
pub(super) fn ha_superficie(q: &QuadroMundo, ponto: Vec3, normal: Vec3) -> bool {
    tocar(q, ponto + normal * 0.06, -normal, 0.12, "").is_some()
}

/// Todos os modelos sólidos do quadro já têm a malha: dá para procurar superfície.
pub(super) fn malhas_prontas(q: &QuadroMundo) -> bool {
    q.modelos
        .iter()
        .all(|m| m.modelo.is_some() || m.def.fisica.is_none())
}

/// Superfície que um raio toca: ponto, normal e o objeto que se move a que ela pertence (ou vazio).
fn tocar(
    q: &QuadroMundo,
    de: Vec3,
    dir: Vec3,
    max: f32,
    fora: &str,
) -> Option<(Vec3, Vec3, String)> {
    let dir = dir.try_normalize()?;
    let corpo = q.entidade(fora).map(|(e, _)| e.corpo).unwrap_or_default();
    let chao = q.raio(de, dir, max, corpo);
    let ate = chao.as_ref().map_or(max, |h| h.t);
    if let Some(a) = acerto_nos_modelos(q, de, dir, ate, fora) {
        // parede e chão não andam: a marca fica no mundo, sem custo por quadro
        let id = q
            .entidades
            .lista
            .get(a.entidade as usize)
            .filter(|e| {
                let f = e.modelo.as_ref().and_then(|m| m.fisica.as_ref());
                f.is_some_and(|f| f.tipo != TipoCorpo::Estatico)
            })
            .map(|e| e.id.clone())
            .unwrap_or_default();
        return Some((de + dir * a.t, a.normal, id));
    }
    chao.map(|h| (h.point, h.normal, String::new()))
}

impl Efeitos {
    pub(super) fn limpar(&mut self) {
        let conta = self.conta;
        *self = Self {
            conta,
            ..Self::default()
        };
    }

    /// O mundo voltou a `agora`: o que é passageiro acaba, e as trincas de antes ficam.
    pub(super) fn voltar(&mut self, agora: f64) {
        let mut vidros = std::mem::take(&mut self.vidros);
        vidros.retain(|v| v.nasceu <= agora);
        self.limpar();
        self.vidros = vidros;
    }

    pub(super) fn guardar(&self, agora: f64) -> Vec<VidroGuardado> {
        let fora = self.vidros.len().saturating_sub(IMPACTOS);
        self.vidros[fora..]
            .iter()
            .map(|v| VidroGuardado {
                idade: (agora - v.nasceu).max(0.0) as f32,
                lugar: v.lugar,
                normal: v.normal,
                giro: v.giro,
                raio: v.raio,
            })
            .collect()
    }

    pub(super) fn restaurar(&mut self, vidros: &[VidroGuardado], agora: f64) {
        self.limpar();
        self.vidros.extend(vidros.iter().map(|v| Vidro {
            lugar: v.lugar,
            normal: v.normal,
            giro: v.giro,
            raio: v.raio,
            nasceu: agora - f64::from(v.idade),
            conferir: true,
        }));
    }

    pub(super) fn a_conferir(&self) -> bool {
        self.vidros.iter().any(|v| v.conferir)
    }

    pub(super) fn conferir(&mut self, ha_superficie: impl Fn(Vec3, Vec3) -> bool) {
        self.vidros
            .retain_mut(|v| !std::mem::take(&mut v.conferir) || ha_superficie(v.lugar, v.normal));
    }

    fn numero(&mut self) -> u64 {
        self.conta += 1;
        self.conta
    }

    fn rajada(&mut self, def: EmissorDef, lugar: Vec3, dir: Vec3, agora: f64) {
        let chave = 0xc0_4ba7_e000_0000 + self.numero();
        if self.rajadas.len() >= RAJADAS {
            self.rajadas.remove(0);
        }
        self.rajadas.push(Rajada {
            dura: f64::from(def.vida.1),
            def: Arc::new(def),
            lugar,
            gira: para(dir),
            nasceu: agora,
            chave,
        });
    }

    /// Lugar no mundo de um nó da arma na mão, pelo quadro anterior.
    fn no_da_arma(m: &Momento<'_>, no: &str, cache: &ExtractCache) -> Option<Vec3> {
        let p = cache.no_da_mao(no)?.w_axis.truncate();
        let (p, _) = na_tela(p, m.na_mao?.campo, m.pose);
        Some(no_mundo(p, m.pose))
    }

    pub(super) fn quadro(
        &mut self,
        m: &Momento<'_>,
        prontos: &[Acontecimento],
        cache: &mut ExtractCache,
    ) {
        let agora = m.agora;
        let passou = self
            .ultimo
            .map_or(0.0, |u| (agora - u).clamp(0.0, 0.1) as f32);
        self.ultimo = Some(agora);
        self.rajadas.retain(|r| agora - r.nasceu < r.dura);
        self.claroes.retain(|c| agora - c.nasceu < CLARAO_S);
        self.capsulas.retain(|c| agora - c.sai < CAPSULA_S);
        self.vidros.retain(|v| agora - v.nasceu < VIDRO_S);
        self.rastros
            .retain(|r| (agora - r.nasceu) as f32 * RASTRO_V < r.alcance);
        if m.respingos {
            self.respingos.quadro(m, prontos, cache);
        } else {
            self.respingos.limpar();
        }
        let mut tiros: Vec<Tiro> = Vec::new();
        for a in prontos {
            match a.tipo.as_str() {
                "combat.attack" => self.ataque(m, a, &mut tiros, cache),
                "combat.impact" => self.impacto(m, a, &mut tiros, cache),
                "combat.hit" => self.acerto(m, a, &mut tiros, cache),
                "combat.death" => {
                    let queimou = matches!(a.texto("tipo"), "fogo" | "explosao");
                    if m.sangue == Sangue::Normal && !queimou && sangra(&m.par.atual, &a.origem) {
                        self.pocas.push((a.tempo_s + POCA_APOS_S, a.origem.clone()));
                    }
                }
                "combat.explosion" => self.explosao(m, a, cache),
                "superficie.rastro" => passagem(&m.par.atual, a, cache),
                "combat.toque" if m.respingos => self.respingos.golpe(m, a),
                _ => {}
            }
        }
        for t in tiros.into_iter().filter(|t| !t.acertou) {
            self.rastro(t.boca, t.dir, RASTRO_LIVRE, agora);
        }
        // o que já nasceu é empurrado pelo tempo que passou
        for c in self
            .capsulas
            .iter_mut()
            .filter(|c| c.sai <= agora && !c.parada)
        {
            c.vel.y -= 9.8 * passou;
            c.lugar += c.vel * passou;
            let w = c.roda * passou;
            c.gira = (Quat::from_scaled_axis(w) * c.gira).normalize();
            if c.lugar.y < c.chao {
                c.lugar.y = c.chao;
                c.vel = Vec3::new(c.vel.x * 0.45, -c.vel.y * 0.32, c.vel.z * 0.45);
                c.roda *= 0.5;
                if c.vel.y < 0.35 {
                    // deitada, no rumo em que estava
                    let f = c.gira * Vec3::Z;
                    let f = Vec3::new(f.x, 0.0, f.z).normalize_or(Vec3::X);
                    c.gira = Quat::from_rotation_arc(Vec3::Z, f);
                    c.parada = true;
                }
            }
        }
        let q = &*m.par.atual;
        let vencidas: Vec<String> = {
            let (ja, resto) = std::mem::take(&mut self.pocas)
                .into_iter()
                .partition(|(t, _)| *t <= agora);
            self.pocas = resto;
            let ja: Vec<(f64, String)> = ja;
            ja.into_iter().map(|x| x.1).collect()
        };
        for id in vencidas {
            if m.sangue != Sangue::Normal {
                continue;
            }
            if let Some(p) = meio_do_corpo(q, &id)
                && let Some((ponto, normal, presa)) =
                    tocar(q, p + Vec3::Y * 0.6, Vec3::NEG_Y, 2.5, &id)
                && normal.y > 0.7
            {
                let raio = 0.34 + 0.14 * sorteio(self.numero());
                cache.marcas_mut().registrar(
                    Marca {
                        tipo: TipoMarca::Poca,
                        ponto,
                        normal,
                        direcao: Vec3::ZERO,
                        raio,
                        cor: m.regras.cor_do_sangue,
                        presa,
                        ..Marca::default()
                    },
                    agora,
                );
            }
        }
    }

    fn rastro(&mut self, de: Vec3, dir: Vec3, alcance: f32, agora: f64) {
        // de muito perto ele só atrapalha a vista
        if alcance > 2.5
            && let Some(dir) = dir.try_normalize()
        {
            let chave = self.numero();
            self.rastros.push(Rastro {
                de,
                dir,
                alcance,
                nasceu: agora,
                chave,
            });
        }
    }

    /// Fecha o tiro que deu neste ponto: rastro da boca até ele.
    fn bateu(&mut self, a: &Acontecimento, ponto: Vec3, tiros: &mut [Tiro], agora: f64) {
        let tiro = tiros
            .iter_mut()
            .rev()
            .find(|t| t.de == a.origem && (t.tempo - a.tempo_s).abs() < 1e-6);
        if let Some(t) = tiro {
            t.acertou = true;
            let d = ponto - t.boca;
            let boca = t.boca;
            self.rastro(boca, d, d.length(), agora);
        }
    }

    fn ataque(
        &mut self,
        m: &Momento<'_>,
        a: &Acontecimento,
        tiros: &mut Vec<Tiro>,
        cache: &ExtractCache,
    ) {
        let Some(arma) = m.regras.armas.get(a.texto("arma")).filter(|x| x.fogo) else {
            return;
        };
        let (Some(ponto), Some(dir)) = (a.vetor("ponto"), a.vetor("direcao")) else {
            return;
        };
        let minha = m.jogador == Some(a.origem.as_str());
        let visao = m.visao.filter(|_| minha);
        let no = visao.map(|v| v.no_clarao.clone()).filter(|n| !n.is_empty());
        let boca = no
            .as_deref()
            .and_then(|n| Self::no_da_arma(m, n, cache))
            .unwrap_or(ponto);
        let n = self.numero();
        self.claroes.push(Clarao {
            no,
            lugar: boca,
            nasceu: a.tempo_s,
            giro: sorteio(n),
        });
        self.rajada(
            EmissorDef {
                rajada: 3,
                vida: (0.25, 0.6),
                velocidade: (0.3, 1.1),
                cone: 14.0,
                raio: 0.01,
                tamanho: (0.03, 0.22),
                cor_inicio: [0.6, 0.6, 0.6, 0.10],
                cor_fim: [0.6, 0.6, 0.6, 0.0],
                gravidade: -0.03,
                arrasto: 3.0,
                ..EmissorDef::default()
            },
            boca + dir * 0.05,
            dir,
            a.tempo_s,
        );
        tiros.push(Tiro {
            de: a.origem.clone(),
            tempo: a.tempo_s,
            boca,
            dir,
            acertou: false,
        });
        // cápsula: sai pela direita de quem atira
        let sai_de = match visao {
            Some(v) if v.no_capsula.is_empty() => None,
            Some(v) => Self::no_da_arma(m, &v.no_capsula, cache),
            None => (ponto.distance(m.pose.position) < 12.0).then_some(ponto - dir * 0.45),
        };
        let Some(lugar) = sai_de else {
            return;
        };
        let direita = dir.cross(Vec3::Y).normalize_or(Vec3::X);
        let r = [1, 2, 3, 4].map(|k| sorteio(n * 8 + k) - 0.5);
        let q = &*m.par.atual;
        let chao = tocar(q, lugar, Vec3::NEG_Y, 6.0, &a.origem).map_or(-1e9, |t| t.0.y);
        // a de repetição manual só solta quando a mão puxa a telha
        let espera = if arma.cadencia_s > 0.6 { 0.32 } else { 0.02 };
        if self.capsulas.len() >= CAPSULAS {
            self.capsulas.remove(0);
        }
        let anda = q.entidade(&a.origem).map_or(Vec3::ZERO, |e| e.1.velocidade);
        self.capsulas.push(Capsula {
            lugar,
            vel: anda + direita * (1.7 + r[0]) + Vec3::Y * (1.5 + r[1]) - dir * (0.3 + 0.4 * r[2]),
            gira: Quat::from_rotation_arc(Vec3::Z, dir.normalize_or(Vec3::Z)),
            roda: Vec3::new(r[0], r[3], r[1]) * 40.0,
            chao: chao + 0.005,
            sai: a.tempo_s + espera,
            parada: false,
            chave: n,
        });
    }

    fn impacto(
        &mut self,
        m: &Momento<'_>,
        a: &Acontecimento,
        tiros: &mut [Tiro],
        cache: &mut ExtractCache,
    ) {
        let (Some(ponto), Some(normal)) = (a.vetor("ponto"), a.vetor("normal")) else {
            return;
        };
        let agora = a.tempo_s;
        self.bateu(a, ponto, tiros, agora);
        let normal = normal.normalize_or(Vec3::Y);
        let dir = a.vetor("direcao").unwrap_or(-normal);
        let material = a.texto("material");
        let reflete = (dir - normal * 2.0 * dir.dot(normal)).normalize_or(normal);
        let sai = (normal + reflete * 0.5).normalize_or(normal);
        let ponta = ponto + normal * 0.01;
        let respingou = m.respingos && self.respingos.tiro(m, a, ponta, sai);
        if respingou && liquido(material) {
            return;
        }
        if liquido(material) {
            self.rajada(
                gotas(Vec3::new(0.55, 0.62, 0.66), 10, 0.022, 2.6),
                ponta,
                normal,
                agora,
            );
            return;
        }
        let tipo = TipoMarca::de_impacto(material);
        if tipo == TipoMarca::Respingo {
            // carne sem vida: a mesma regra do sangue
            if m.sangue > Sangue::Desligado {
                self.sangue_no_corpo(m, &a.alvo, ponto, normal, dir, agora, cache);
            }
            return;
        }
        let fogo = m.regras.armas.get(a.texto("arma")).is_none_or(|x| x.fogo);
        let po = po_de(material);
        let semente = semente_do_lugar(ponto);
        let varia = 0.85 + 0.35 * semente;
        // meia largura da caixa: o desenho, dentro dela, tem o tamanho real do estrago
        let raio = match tipo {
            // os raios mais longos quase chegam à borda da imagem
            TipoMarca::Estilhaco => 0.115 * varia,
            TipoMarca::Amassado => 0.05,
            TipoMarca::Lasca => 0.055,
            _ => 0.11,
        };
        if tipo == TipoMarca::Estilhaco {
            // o vidro transparente é desenhado depois das marcas: a dele é uma imagem colada na face
            if self.vidros.len() >= VIDROS {
                self.vidros.remove(0);
            }
            self.vidros.push(Vidro {
                lugar: ponto,
                normal,
                giro: semente * std::f32::consts::TAU,
                raio,
                nasceu: agora,
                conferir: false,
            });
        } else {
            cache.marcas_mut().registrar(
                Marca {
                    tipo,
                    ponto,
                    normal,
                    // golpe de lâmina marca no rumo dele; bala fura em qualquer giro
                    direcao: if tipo == TipoMarca::Lasca {
                        sentido_da_tabua(&m.par.atual, ponto, normal)
                    } else if fogo {
                        Vec3::ZERO
                    } else {
                        dir
                    },
                    raio,
                    cor: po,
                    presa: a.alvo.clone(),
                    ..Marca::default()
                },
                agora,
            );
        }
        match tipo {
            _ if respingou => {}
            TipoMarca::Amassado => {
                self.rajada(
                    EmissorDef {
                        rajada: 9,
                        vida: (0.10, 0.32),
                        velocidade: (2.0, 7.0),
                        cone: 42.0,
                        raio: 0.004,
                        tamanho: (0.014, 0.004),
                        cor_inicio: [9.0, 5.2, 1.8, 1.0],
                        cor_fim: [5.0, 1.4, 0.2, 0.0],
                        gravidade: 1.0,
                        arrasto: 2.0,
                        aditivo: true,
                        ..EmissorDef::default()
                    },
                    ponta,
                    sai,
                    agora,
                );
            }
            TipoMarca::Estilhaco => {
                self.rajada(
                    cacos(Vec3::new(0.75, 0.82, 0.84), 12, 0.014, 2.4),
                    ponta,
                    normal,
                    agora,
                );
            }
            _ => {
                let muito = solto(material);
                self.rajada(
                    cacos(po * 0.8, if muito { 12 } else { 7 }, 0.016, 2.8),
                    ponta,
                    sai,
                    agora,
                );
                self.rajada(
                    EmissorDef {
                        rajada: if muito { 6 } else { 4 },
                        vida: (0.35, 0.9),
                        velocidade: (0.4, 1.8),
                        cone: 28.0,
                        raio: 0.015,
                        tamanho: (0.05, if muito { 0.42 } else { 0.30 }),
                        cor_inicio: [po.x, po.y, po.z, 0.34],
                        cor_fim: [po.x, po.y, po.z, 0.0],
                        gravidade: 0.04,
                        arrasto: 4.0,
                        ..EmissorDef::default()
                    },
                    ponta,
                    normal,
                    agora,
                );
            }
        }
    }

    fn acerto(
        &mut self,
        m: &Momento<'_>,
        a: &Acontecimento,
        tiros: &mut [Tiro],
        cache: &mut ExtractCache,
    ) {
        let Some(ponto) = a.vetor("ponto") else {
            return;
        };
        self.bateu(a, ponto, tiros, a.tempo_s);
        // dano sem golpe (fogo, fome) vem com direção zero
        let dir = a.vetor("direcao").unwrap_or(Vec3::ZERO).normalize_or_zero();
        let sem = dir == Vec3::ZERO || matches!(a.texto("tipo"), "fogo" | "explosao");
        // o próprio jogador, visto por dentro, não suja a câmera
        let eu = m.jogador == Some(a.alvo.as_str());
        if m.sangue == Sangue::Desligado || sem || eu || !sangra(&m.par.atual, &a.alvo) {
            return;
        }
        self.sangue_no_corpo(m, &a.alvo, ponto, -dir, dir, a.tempo_s, cache);
        if m.sangue != Sangue::Normal {
            return;
        }
        let q = &*m.par.atual;
        self.rajada(
            gotas(m.regras.cor_do_sangue, 12, 0.020, 2.4),
            ponto,
            dir + Vec3::Y * 0.25,
            a.tempo_s,
        );
        // na superfície atrás do alvo; sem parede perto, algumas caem no chão
        let n = self.numero();
        let atras = tocar(q, ponto, dir, RESPINGO_M, &a.alvo).or_else(|| {
            let de = ponto + dir * (0.4 + 0.6 * sorteio(n));
            tocar(q, de, Vec3::NEG_Y, 2.2, &a.alvo)
        });
        if let Some((p, normal, presa)) = atras {
            let perto = 1.0 - p.distance(ponto) / (RESPINGO_M * 1.6);
            cache.marcas_mut().registrar(
                Marca {
                    tipo: TipoMarca::Respingo,
                    ponto: p,
                    normal,
                    direcao: dir,
                    raio: 0.12 + 0.12 * perto.clamp(0.0, 1.0) * (0.6 + 0.8 * sorteio(n + 3)),
                    cor: m.regras.cor_do_sangue,
                    presa,
                    ..Marca::default()
                },
                a.tempo_s,
            );
        }
    }

    /// Marca no corpo e um respingo pequeno: o que aparece já no modo reduzido.
    #[expect(
        clippy::too_many_arguments,
        reason = "um golpe tem lugar, face, rumo e instante"
    )]
    fn sangue_no_corpo(
        &mut self,
        m: &Momento<'_>,
        alvo: &str,
        ponto: Vec3,
        normal: Vec3,
        dir: Vec3,
        agora: f64,
        cache: &mut ExtractCache,
    ) {
        let cor = m.regras.cor_do_sangue;
        let n = self.numero();
        self.rajada(gotas(cor, 5, 0.014, 1.2), ponto, normal, agora);
        cache.marcas_mut().registrar(
            Marca {
                tipo: TipoMarca::Respingo,
                // a cápsula é mais larga que o corpo: procura a pele logo atrás do ponto
                ponto: ponto + dir * 0.12,
                normal,
                direcao: Vec3::ZERO,
                raio: 0.070 + 0.030 * sorteio(n),
                cor,
                presa: alvo.to_string(),
                fundo: 0.26,
                ..Marca::default()
            },
            agora,
        );
    }

    fn explosao(&mut self, m: &Momento<'_>, a: &Acontecimento, cache: &mut ExtractCache) {
        let Some(p) = a.vetor("ponto") else {
            return;
        };
        let raio = a
            .dados
            .get("raio")
            .and_then(world::Value::as_f32)
            .unwrap_or(3.0);
        let de = p + Vec3::Y * 0.3;
        if let Some((ponto, normal, presa)) = tocar(&m.par.atual, de, Vec3::NEG_Y, 2.0, "") {
            cache.marcas_mut().registrar(
                Marca {
                    tipo: TipoMarca::Queimado,
                    ponto,
                    normal,
                    direcao: Vec3::ZERO,
                    raio: (raio * 0.35).clamp(0.4, 2.0),
                    cor: Vec3::splat(0.02),
                    presa,
                    ..Marca::default()
                },
                a.tempo_s,
            );
        }
    }

    pub(super) fn luzes(&self, agora: f64, out: &mut Vec<LuzCena>) {
        for c in self.claroes.iter().rev().take(4) {
            let resta = 1.0 - ((agora - c.nasceu) / CLARAO_S).clamp(0.0, 1.0) as f32;
            out.push(LuzCena {
                forma: FormaLuz::Ponto,
                posicao: c.lugar,
                cor: Vec3::new(1.0, 0.72, 0.36),
                intensidade: 260.0 * resta,
                alcance: 9.0,
                sombras: false,
                ..LuzCena::default()
            });
        }
    }

    pub(super) fn desenhar(
        &self,
        agora: f64,
        pose: &CameraPose,
        na_mao: Option<&NaMao>,
        cache: &ExtractCache,
        cena: &mut RenderScene,
    ) {
        let emissor = |def: &Arc<EmissorDef>, chave, lugar, gira, nasceu| EmissorCena {
            chave,
            def: def.clone(),
            textura: None,
            transform: sim_core::Transform {
                translation: lugar,
                rotation: gira,
                ..Default::default()
            },
            tempo: agora,
            ligado_em: None,
            desligado_em: None,
            rajadas: vec![nasceu],
            seguidas: None,
            estilo: Default::default(),
        };
        self.respingos.desenhar(agora, pose.position, cena);
        cena.emissores.extend(
            self.rajadas
                .iter()
                .map(|r| emissor(&r.def, r.chave, r.lugar, r.gira, r.nasceu)),
        );
        for (i, c) in self.claroes.iter().enumerate() {
            let (mut lugar, mut k) = (c.lugar, 1.0);
            if let Some(no) = &c.no
                && let Some(mao) = na_mao
                && let Some(n) = cache.no_da_mao(no)
            {
                // na linha do olho até a boca, bem perto: aparece igual e a parede encostada não o corta
                let (p, campo) = na_tela(n.w_axis.truncate(), mao.campo, pose);
                let perto = (PERTO / p.length().max(1e-3)).min(1.0);
                lugar = no_mundo(p * perto, pose);
                k = perto * campo;
            }
            // a chave muda com o quadro: assim o emissor não guarda por onde passou e segue a câmera
            let chave = agora.to_bits() ^ ((i as u64 + 1) << 56);
            let t = 0.12 + 0.05 * c.giro;
            // halo fraco, e a chama em pontas por cima
            for (j, (tam, cor, textura)) in [
                (t * 1.5, [1.6, 0.75, 0.22, 0.30], None),
                (t, [15.0, 9.5, 4.2, 1.0], Some(chama())),
            ]
            .into_iter()
            .enumerate()
            {
                let def = Arc::new(EmissorDef {
                    rajada: 1,
                    vida: (CLARAO_S as f32, CLARAO_S as f32),
                    velocidade: (0.0, 0.0),
                    raio: 0.0,
                    tamanho: (tam * k, tam * k * 1.25),
                    cor_inicio: cor,
                    cor_fim: [cor[0] * 0.5, cor[1] * 0.35, cor[2] * 0.2, 0.0],
                    aditivo: true,
                    ..EmissorDef::default()
                });
                let mut e = emissor(
                    &def,
                    chave ^ ((j as u64 + 1) << 48),
                    lugar,
                    Quat::IDENTITY,
                    c.nasceu,
                );
                e.textura = textura;
                cena.emissores.push(e);
            }
        }
        for c in self.capsulas.iter().filter(|c| c.sai <= agora) {
            let resta = (CAPSULA_S - (agora - c.sai)) as f32;
            // some encolhendo no último instante
            let s = (resta / 0.3).clamp(0.05, 1.0);
            let mut x = ModeloCena::novo(
                capsula(),
                Mat4::from_scale_rotation_translation(
                    Vec3::new(0.0052, 0.0052, 0.024) * s,
                    c.gira,
                    c.lugar,
                ),
            );
            x.chave = 0xca95_0000_0000_0000 ^ c.chave;
            x.sem_sombra = true;
            cena.modelos.push(x);
        }
        for r in &self.rastros {
            let ponta = ((agora - r.nasceu).max(0.0) as f32 * RASTRO_V + RASTRO_M).min(r.alcance);
            let cauda = (ponta - RASTRO_M).max(0.6);
            if ponta <= cauda {
                continue;
            }
            let meio = r.de + r.dir * (ponta + cauda) * 0.5;
            // de longe fica mais largo, para não sumir entre os pixels
            let largo = (meio.distance(pose.position) * 0.0011).clamp(0.004, 0.03);
            let mut x = ModeloCena::novo(
                rastro(),
                Mat4::from_scale_rotation_translation(
                    Vec3::new(largo, largo, ponta - cauda),
                    Quat::from_rotation_arc(Vec3::Z, r.dir),
                    meio,
                ),
            );
            x.chave = 0x7a57_0000_0000_0000 ^ r.chave;
            x.sem_sombra = true;
            cena.modelos.push(x);
        }
        for v in &self.vidros {
            let (a, b) = v.normal.any_orthonormal_pair();
            let (s, c) = v.giro.sin_cos();
            let some = ((VIDRO_S - (agora - v.nasceu)) as f32 / 2.0).clamp(0.0, 1.0);
            // do lado de quem olha
            let lado = v.normal * (pose.position - v.lugar).dot(v.normal).signum();
            cena.sprites.push(SpriteCena {
                textura: estilhaco((v.giro * 1000.0) as usize),
                centro: v.lugar + lado * 0.004,
                direita: (a * c + b * s) * v.raio,
                cima: (b * c - a * s) * v.raio,
                uv: [0.0, 0.0, 1.0, 1.0],
                cor: [1.0, 1.0, 1.0, some],
                camada: 0,
                voltado: false,
                destaque: crate::scene::Highlight::Nenhum,
            });
        }
    }
}

/// Roda ou pé sujo que marcou o chão.
fn passagem(q: &QuadroMundo, a: &Acontecimento, cache: &mut ExtractCache) {
    let numero = |k: &str| a.dados.get(k).and_then(world::Value::as_f32);
    let (Some(ponto), Some(normal), Some(raio)) =
        (a.vetor("pos"), a.vetor("normal"), numero("raio"))
    else {
        return;
    };
    // pó e água não carimbam uma sola lisa nas folhas: ali, quem mostra a pisada é a folha deitada
    if matches!(a.texto("canal"), "poeira" | "molhado") && cache.tem_folhas() && capim_em(q, ponto)
    {
        return;
    }
    let cor = match a.texto("canal") {
        "molhado" => Vec3::splat(0.03),
        "poeira" => Vec3::new(0.40, 0.34, 0.26),
        "neve" => Vec3::splat(0.75),
        "fuligem" => Vec3::splat(0.015),
        "extra" => a.vetor("cor").map_or(Vec3::splat(0.1), |c| {
            Vec3::from_array(c.to_array().map(crate::debug::srgb_to_linear))
        }),
        _ => Vec3::new(0.085, 0.055, 0.032),
    };
    let pneu = a.texto("tipo") == "pneu";
    let forca = numero("forca").unwrap_or(1.0).clamp(0.0, 1.0);
    let cor = if !pneu && a.texto("canal") == "lama" {
        // a lama grossa dos primeiros passos fecha a cor; dali em diante o tom não muda
        let t = ((forca - 0.35) / 0.2).clamp(0.0, 1.0);
        cor * (1.0 - 0.65 * t * t * (3.0 - 2.0 * t))
    } else {
        cor
    };
    let comprimento = numero("comprimento").unwrap_or(0.0).max(0.0);
    cache.marcas_mut().registrar(
        Marca {
            tipo: if pneu {
                TipoMarca::Pneu
            } else {
                TipoMarca::Pegada
            },
            ponto,
            normal,
            direcao: a.vetor("direcao").unwrap_or(Vec3::ZERO),
            raio,
            cor,
            presa: a.alvo.clone(),
            // a ponta do desenho desbota: a sobra emenda um trecho no outro
            comprimento: comprimento * if pneu { 1.15 } else { 1.0 },
            // pouca lama já cobre: um quinto do que a sola carrega ainda marca o piso
            forca: 1.0 - (1.0 - forca).powi(3),
            ..Marca::default()
        },
        a.tempo_s,
    );
}

/// Gotas que caem.
fn gotas(cor: Vec3, quantas: u32, tamanho: f32, v: f32) -> EmissorDef {
    EmissorDef {
        rajada: quantas,
        vida: (0.25, 0.55),
        velocidade: (v * 0.35, v),
        cone: 32.0,
        raio: 0.01,
        tamanho: (tamanho, tamanho * 0.6),
        cor_inicio: [cor.x, cor.y, cor.z, 0.95],
        cor_fim: [cor.x, cor.y, cor.z, 0.6],
        gravidade: 1.0,
        arrasto: 0.6,
        ..EmissorDef::default()
    }
}

/// Pedaços miúdos que saltam da superfície.
fn cacos(cor: Vec3, quantos: u32, tamanho: f32, v: f32) -> EmissorDef {
    EmissorDef {
        cone: 48.0,
        vida: (0.25, 0.65),
        cor_fim: [cor.x, cor.y, cor.z, 0.8],
        ..gotas(cor, quantos, tamanho, v)
    }
}

/// Cilindro de raio 1 e comprimento 1 ao longo de Z.
fn cilindro(nome: &str, lados: u32, material: MaterialVisual) -> Arc<Modelo> {
    let mut p = Parte {
        material: Some(0),
        ..Parte::default()
    };
    let ponto = |i: u32| {
        let a = i as f32 / lados as f32 * std::f32::consts::TAU;
        Vec3::new(a.cos(), a.sin(), 0.0)
    };
    for i in 0..lados {
        let (a, b) = (ponto(i), ponto(i + 1));
        let z = Vec3::Z * 0.5;
        let k = p.posicoes.len() as u32;
        p.posicoes.extend([a - z, b - z, b + z, a + z]);
        p.normais.extend([a, b, b, a]);
        p.indices.extend([k, k + 1, k + 2, k, k + 2, k + 3]);
        for (lado, volta) in [(1.0f32, false), (-1.0, true)] {
            let k = p.posicoes.len() as u32;
            p.posicoes.extend([z * lado, a + z * lado, b + z * lado]);
            p.normais.extend([Vec3::Z * lado; 3]);
            p.indices.extend(if volta {
                [k, k + 2, k + 1]
            } else {
                [k, k + 1, k + 2]
            });
        }
    }
    p.uvs = vec![Vec2::ZERO; p.posicoes.len()];
    let limites = Aabb::new(Vec3::new(-1.0, -1.0, -0.5), Vec3::new(1.0, 1.0, 0.5));
    Arc::new(Modelo {
        nome: nome.into(),
        malhas: vec![Malha {
            nome: nome.into(),
            niveis: vec![NivelMalha {
                tela_min: 0.0,
                partes: vec![p],
            }],
            limites,
            fechada: true,
            ..Malha::default()
        }],
        materiais: vec![material],
        nos: vec![No {
            nome: nome.into(),
            pai: None,
            local: Default::default(),
            malha: Some(0),
            esqueleto: None,
            luz: None,
            pesos: Vec::new(),
        }],
        limites,
        ..Modelo::default()
    })
}

fn capsula() -> Arc<Modelo> {
    static M: OnceLock<Arc<Modelo>> = OnceLock::new();
    M.get_or_init(|| {
        cilindro(
            "capsula",
            10,
            MaterialVisual {
                nome: "latao".into(),
                cor_base: Vec4::new(0.72, 0.50, 0.18, 1.0),
                metalico: 0.8,
                rugosidade: 0.35,
                ..MaterialVisual::default()
            },
        )
    })
    .clone()
}

fn rastro() -> Arc<Modelo> {
    static M: OnceLock<Arc<Modelo>> = OnceLock::new();
    M.get_or_init(|| {
        cilindro(
            "rastro",
            5,
            MaterialVisual {
                nome: "rastro".into(),
                cor_base: Vec4::new(1.0, 0.78, 0.42, 1.0),
                emissivo: Vec3::new(3.0, 1.9, 0.8),
                sem_luz: true,
                ..MaterialVisual::default()
            },
        )
    })
    .clone()
}

/// Chama da boca do cano: miolo e pontas desiguais que afinam para fora, com alfa.
fn chama() -> Arc<Textura> {
    const N: u32 = 96;
    const PONTAS: usize = 6;
    static T: OnceLock<Arc<Textura>> = OnceLock::new();
    T.get_or_init(|| {
        let mut rgba = Vec::with_capacity((N * N * 4) as usize);
        for y in 0..N {
            for x in 0..N {
                let p = Vec2::new(x as f32 + 0.5, y as f32 + 0.5) / N as f32 * 2.0 - 1.0;
                let r = p.length();
                let a = p.y.atan2(p.x);
                let mut forca = (1.0 - r / 0.42).clamp(0.0, 1.0).powf(0.8);
                for k in 0..PONTAS {
                    let s = |n: usize| sorteio((k * 3 + n + 400) as u64);
                    let rumo = (k as f32 + 0.6 * s(0)) / PONTAS as f32 * std::f32::consts::TAU;
                    let comprido = 0.55 + 0.42 * s(1);
                    let (ao_longo, de_lado) = (r * (a - rumo).cos(), r * (a - rumo).sin().abs());
                    if ao_longo > 0.0 {
                        let t = (1.0 - ao_longo / comprido).clamp(0.0, 1.0);
                        let largura = 0.17 * t + 0.004;
                        forca = forca.max((1.0 - de_lado / largura).clamp(0.0, 1.0) * t.sqrt());
                    }
                }
                rgba.extend([255, 255, 255, (forca.min(1.0) * 255.0) as u8]);
            }
        }
        Arc::new(Textura {
            nome: "chama".into(),
            largura: N,
            altura: N,
            srgb: true,
            repetir: false,
            espelhar: false,
            pixelada: false,
            rgba,
        })
    })
    .clone()
}

/// Desenhos diferentes de vidro trincado.
const TRINCAS: usize = 4;

/// Força da trinca `variante` no ponto `p` (−1..1): vidro moído no meio, raios de comprimentos bem diferentes que
/// afinam e somem aos poucos, e pedaços soltos de anel entre eles.
fn trinca(p: Vec2, variante: usize) -> f32 {
    let sorte = |k: usize| sorteio((variante * 1009 + k + 17) as u64);
    let raios = 9 + (sorte(0) * 5.0) as usize;
    let r = p.length();
    let a = p.y.atan2(p.x) / std::f32::consts::TAU + 0.5;
    let mut forca = 0.0f32;
    for k in 0..raios {
        let s = |n: usize| sorte(10 + k * 6 + n);
        let torto = (r * (7.0 + 6.0 * s(0)) + s(1) * 6.0).sin() * 0.007;
        let alvo = (k as f32 + 0.75 * s(2)) / raios as f32 + torto;
        let d = (a - alvo).abs();
        let d = d.min(1.0 - d) * std::f32::consts::TAU * r;
        // a maioria fica curta; um ou outro vai longe
        let fim = 0.30 + 0.68 * s(3).powf(1.8);
        let resta = (1.0 - r / fim).max(0.0);
        let largo = 0.012 + 0.05 * resta;
        forca = forca.max((1.0 - d / largo).clamp(0.0, 1.0).sqrt() * resta.powf(0.7));
    }
    let gomo = (a * raios as f32) as usize % raios;
    for (volta, (raio, peso)) in [(0.24, 0.85), (0.44, 0.55)].into_iter().enumerate() {
        let s = |n: usize| sorte(200 + volta * 60 + gomo * 3 + n);
        // só alguns gomos quebraram em anel, e cada um numa distância
        if s(0) < 0.55 {
            let alvo = raio + 0.12 * (s(1) - 0.5);
            forca = forca.max((1.0 - (r - alvo).abs() / 0.03).clamp(0.0, 1.0) * peso);
        }
    }
    forca.max((1.0 - r / 0.24).clamp(0.0, 1.0).sqrt())
}

/// Vidro trincado: furo e trinca, com alfa.
fn estilhaco(variante: usize) -> Arc<Textura> {
    const N: u32 = 256;
    static T: [OnceLock<Arc<Textura>>; TRINCAS] = [const { OnceLock::new() }; TRINCAS];
    let variante = variante % TRINCAS;
    T[variante]
        .get_or_init(|| {
            let mut rgba = Vec::with_capacity((N * N * 4) as usize);
            for y in 0..N {
                for x in 0..N {
                    let p = Vec2::new(x as f32 + 0.5, y as f32 + 0.5) / N as f32 * 2.0 - 1.0;
                    let furo = p.length() < 0.075;
                    let cor = if furo { 8 } else { 238 };
                    let alfa = if furo {
                        1.0
                    } else {
                        trinca(p, variante) * 0.95
                    };
                    rgba.extend([cor, cor, cor, (alfa * 255.0) as u8]);
                }
            }
            Arc::new(Textura {
                nome: format!("estilhaco{variante}"),
                largura: N,
                altura: N,
                srgb: true,
                repetir: false,
                espelhar: false,
                pixelada: false,
                rgba,
            })
        })
        .clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ponto_da_mao_cai_no_mesmo_pixel() {
        let pose = CameraPose {
            projection: Projection::Perspectiva {
                fov: 75f32.to_radians(),
                near: 0.05,
                far: 400.0,
            },
            ..CameraPose::default()
        };
        let campo = 55f32.to_radians();
        let p = Vec3::new(0.12, -0.10, -0.6);
        let visto = Vec2::new(p.x, p.y) / -p.z / (campo * 0.5).tan();
        let (w, _) = na_tela(p, campo, &pose);
        let c = pose.projection_matrix(1.0) * w.extend(1.0);
        let do_mundo = Vec2::new(c.x, c.y) / c.w;
        assert!((visto - do_mundo).length() < 1e-4, "{visto} {do_mundo}");
    }

    #[test]
    fn materiais_soltos_e_liquidos() {
        assert!(liquido("agua_doce") && !liquido("concreto"));
        assert!(solto("areia_seca") && !solto("ferro"));
    }

    #[test]
    fn trinca_some_antes_da_borda_e_tem_raios_desiguais() {
        for v in 0..TRINCAS {
            let em = |a: f32, r: f32| trinca(Vec2::from_angle(a) * r, v);
            let volta = || (0..720).map(|i| i as f32 / 720.0 * std::f32::consts::TAU);
            // nada encosta no fim da imagem: não há corte reto
            assert!(volta().all(|a| em(a, 0.985) < 0.05), "variante {v}");
            let quantos = |r: f32| volta().filter(|a| em(*a, r) > 0.12).count();
            assert!(
                quantos(0.35) > quantos(0.6) && quantos(0.6) > 0,
                "variante {v}"
            );
        }
    }

    #[test]
    fn voltar_no_tempo_tira_so_o_que_veio_depois() {
        let mut e = Efeitos::default();
        let vidro = |idade| VidroGuardado {
            idade,
            lugar: Vec3::ZERO,
            normal: Vec3::Z,
            giro: 0.0,
            raio: 0.09,
        };
        e.restaurar(&[vidro(8.0), vidro(1.0)], 10.0);
        e.voltar(5.0);
        assert_eq!(e.vidros.len(), 1);
        assert_eq!(e.vidros[0].nasceu, 2.0);
    }

    #[test]
    fn tabua_segue_a_face_da_peca() {
        let q = QuadroMundo::default();
        // sem peça no ponto: horizontal em parede de frente e de lado
        assert_eq!(sentido_da_tabua(&q, Vec3::ZERO, Vec3::Z), Vec3::X);
        assert_eq!(sentido_da_tabua(&q, Vec3::ZERO, Vec3::X), Vec3::Z);
        assert_eq!(sentido_da_tabua(&q, Vec3::ZERO, Vec3::Y), Vec3::X);
    }

    #[test]
    fn chama_nao_toca_a_borda() {
        let t = chama();
        let n = t.largura as usize;
        let alfa = |x: usize, y: usize| t.rgba[(y * n + x) * 4 + 3];
        for i in 0..n {
            let borda = [alfa(i, 0), alfa(i, n - 1), alfa(0, i), alfa(n - 1, i)];
            assert!(borda.iter().all(|a| *a < 40), "{borda:?}");
        }
        assert!(alfa(n / 2, n / 2) > 200);
    }

    #[test]
    fn faces_do_cilindro_olham_para_fora() {
        let m = capsula();
        let p = &m.malhas[0].niveis[0].partes[0];
        for t in p.indices.as_chunks::<3>().0 {
            let [a, b, c] = t.map(|i| p.posicoes[i as usize]);
            let n = (b - a).cross(c - a);
            assert!(n.dot(p.normais[t[0] as usize]) > 0.0);
        }
    }
}
