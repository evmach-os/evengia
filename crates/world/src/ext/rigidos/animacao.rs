//! Animação de modelos e sprites: papéis automáticos, clipes por comando, transição e marcas.
//!
//! O estado (clipe, instante, mistura) é do mundo e vai no snapshot; as matrizes são calculadas só
//! ao publicar o quadro ou quando um encaixe precisa da pose.

use crate::scene::AnimacaoDef;
use glam::{Mat4, Quat, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use visual::{Modelo, PoseLocal};

/// Papéis automáticos, com o substituto de cada um quando o modelo não tem o clipe.
const SUBSTITUTOS: [(&str, &str); 8] = [
    ("correr", "trotar"),
    ("trotar", "andar"),
    ("nadar", "andar"),
    ("agachar", "parado"),
    ("cair", "pular"),
    ("pular", "parado"),
    ("andar", "parado"),
    ("ferido", ""),
];

/// Quanto o clipe de andar pode se adiantar ou atrasar para entrar no compasso dos pés.
const ACERTO: f32 = 0.25;
/// Quanto o quadril desce com os joelhos no mais fundo, em comprimentos de perna.
const AGACHA: f32 = 0.16;

/// Um clipe tocando.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tocando {
    /// Nome do clipe.
    pub clipe: String,
    /// Instante, s.
    pub t: f32,
    /// Velocidade.
    pub velocidade: f32,
    /// Recomeça no fim.
    pub repetir: bool,
}

/// Animador de uma entidade.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Animador {
    /// Clipe atual.
    pub atual: Option<Tocando>,
    /// Clipe de onde vem a transição.
    pub anterior: Option<Tocando>,
    /// Avanço da transição, 0..1.
    pub mistura: f32,
    transicao: f32,
    /// O atual veio de um comando e vale até o fim (ou até outro).
    comando: bool,
    terminou: bool,
}

/// O que aconteceu na animação num passo.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum AvisoAnimacao {
    Fim(String),
    Marca { clipe: String, marca: String },
}

/// Clipes que a entidade tem: nome → duração, s.
pub(super) trait Clipes {
    /// Nome exato e duração de um clipe.
    fn achar(&self, nome: &str) -> Option<(String, f32)>;
}

impl Clipes for Modelo {
    fn achar(&self, nome: &str) -> Option<(String, f32)> {
        let c = &self.clipes[self.clipe(nome)?];
        Some((c.nome.clone(), c.duracao))
    }
}

/// Animações de sprite: primeiro quadro, quantidade e quadros por segundo.
impl Clipes for BTreeMap<String, (u32, u32, f32)> {
    fn achar(&self, nome: &str) -> Option<(String, f32)> {
        let (_, n, fps) = self.get(nome)?;
        Some((nome.to_string(), *n as f32 / fps.max(0.01)))
    }
}

/// Clipe de um papel: a tabela da entidade, o clipe com o nome do papel ou o de um substituto.
pub(super) fn clipe_do_papel(
    papel: &str,
    def: Option<&AnimacaoDef>,
    clipes: &dyn Clipes,
) -> Option<String> {
    let mut papel = papel;
    for _ in 0..4 {
        let nome = def
            .and_then(|d| d.clipes.get(papel))
            .map_or(papel, String::as_str);
        if let Some((n, _)) = clipes.achar(nome) {
            return Some(n);
        }
        papel = SUBSTITUTOS.iter().find(|(p, _)| *p == papel)?.1;
    }
    None
}

/// `nome` é o clipe do papel `morrer` ou uma variação dele (`morrer_frente`), escolhida pelas regras.
pub(super) fn queda(nome: &str, def: Option<&AnimacaoDef>, clipes: &dyn Clipes) -> bool {
    clipe_do_papel("morrer", def, clipes)
        .and_then(|c| nome.strip_prefix(c.as_str()).map(str::to_string))
        .is_some_and(|r| r.is_empty() || r.starts_with('_'))
}

impl Animador {
    /// Clipe de comando ainda tocando.
    pub fn em_comando(&self) -> bool {
        self.comando && self.atual.is_some()
    }

    pub(super) fn tocando(&self, clipe: &str) -> bool {
        self.atual.as_ref().is_some_and(|a| a.clipe == clipe)
    }

    /// Passa a tocar um clipe com transição. Pedir o que já toca só ajusta a velocidade.
    pub(super) fn tocar(
        &mut self,
        clipe: &str,
        velocidade: f32,
        repetir: bool,
        transicao: f32,
        comando: bool,
    ) {
        if let Some(a) = &mut self.atual
            && a.clipe == clipe
            && !comando
        {
            a.velocidade = velocidade;
            a.repetir = repetir;
            self.comando = false;
            return;
        }
        self.anterior = self.atual.take().filter(|_| transicao > 0.0);
        self.mistura = if self.anterior.is_some() { 0.0 } else { 1.0 };
        self.transicao = transicao.max(0.0);
        self.atual = Some(Tocando {
            clipe: clipe.to_string(),
            t: 0.0,
            velocidade,
            repetir,
        });
        self.comando = comando;
        self.terminou = false;
    }

    /// Leva o clipe de andar ao compasso dos pés, só pela velocidade: ele se acerta aos poucos, sem saltar. `pisa` é a
    /// fração do clipe em que o pé esquerdo pousa, que é quando `fase` passa por 0.
    pub(super) fn acompanhar(&mut self, pisa: f32, fase: f32, ritmo: f32, duracao: f32) {
        let Some(a) = self.atual.as_mut().filter(|_| duracao > 0.0) else {
            return;
        };
        let quer = (pisa + fase).rem_euclid(1.0);
        if a.t == 0.0 {
            // acabou de entrar: já começa no compasso
            a.t = quer * duracao;
        }
        let falta = quer - (a.t / duracao).rem_euclid(1.0);
        let falta = falta - falta.round();
        a.velocidade = duracao * ritmo * (1.0 + (4.0 * falta).clamp(-ACERTO, ACERTO));
    }

    /// Larga o comando: o próximo papel automático assume.
    pub(super) fn soltar(&mut self) {
        self.comando = false;
    }

    pub(super) fn avancar(
        &mut self,
        dt: f32,
        clipes: &dyn Clipes,
        def: Option<&AnimacaoDef>,
    ) -> Vec<AvisoAnimacao> {
        let mut avisos = Vec::new();
        if self.mistura < 1.0 {
            self.mistura = if self.transicao > 0.0 {
                (self.mistura + dt / self.transicao).min(1.0)
            } else {
                1.0
            };
            if self.mistura >= 1.0 {
                self.anterior = None;
            }
        }
        if let Some(a) = &mut self.anterior {
            a.t += dt * a.velocidade;
        }
        let Some(a) = &mut self.atual else {
            return avisos;
        };
        let Some((_, duracao)) = clipes.achar(&a.clipe) else {
            self.atual = None;
            self.comando = false;
            return avisos;
        };
        if self.terminou {
            return avisos;
        }
        let de = a.t;
        a.t += dt * a.velocidade;
        if let Some(marcas) = def.and_then(|d| d.marcas.get(&a.clipe)) {
            for (t, nome) in marcas {
                let passou = if a.repetir && duracao > 0.0 {
                    // quantas vezes o instante foi cruzado, com o ciclo se repetindo
                    ((a.t - t) / duracao).floor() > ((de - t) / duracao).floor()
                } else {
                    de.min(a.t) <= *t && *t < de.max(a.t)
                };
                if passou {
                    avisos.push(AvisoAnimacao::Marca {
                        clipe: a.clipe.clone(),
                        marca: nome.clone(),
                    });
                }
            }
        }
        if a.repetir {
            // mantém o instante pequeno, para não perder precisão em jogos longos
            if duracao > 0.0 {
                a.t = a.t.rem_euclid(duracao);
            }
        } else if a.t >= duracao || a.t < 0.0 {
            a.t = a.t.clamp(0.0, duracao);
            self.terminou = true;
            self.comando = false;
            avisos.push(AvisoAnimacao::Fim(a.clipe.clone()));
        }
        avisos
    }

    /// Pose dos nós do modelo agora.
    pub(super) fn pose(&self, m: &Modelo) -> PoseLocal {
        let mut base = PoseLocal::repouso(m);
        let aplicar = |a: &Tocando, p: &mut PoseLocal| {
            if let Some(k) = m.clipe(&a.clipe) {
                visual::amostrar_clipe(&m.clipes[k], a.t, a.repetir, p);
            }
        };
        if let Some(a) = &self.anterior {
            aplicar(a, &mut base);
        }
        if let Some(a) = &self.atual {
            if self.anterior.is_some() && self.mistura < 1.0 {
                let mut novo = PoseLocal::repouso(m);
                aplicar(a, &mut novo);
                visual::misturar_poses(&mut base, &novo, self.mistura);
            } else {
                base = PoseLocal::repouso(m);
                aplicar(a, &mut base);
            }
        }
        base
    }
}

/// Fração do clipe em que o pé esquerdo pousa: a marca `passo` ou, sem ela, a altura dos ossos dos pés. `None` se o
/// clipe não é um ciclo de duas passadas ou os ossos não têm nome de pé.
pub(super) fn pisada_do_clipe(m: &Modelo, clipe: &str, def: Option<&AnimacaoDef>) -> Option<f32> {
    let c = &m.clipes[m.clipe(clipe)?];
    if c.duracao <= 0.0 {
        return None;
    }
    let marca = def.and_then(|d| d.marcas.get(clipe)).and_then(|v| {
        let do_pe = |e: bool| {
            v.iter()
                .find(|(_, n)| n.starts_with("passo") && (!e || esquerdo(n)))
        };
        do_pe(true).or_else(|| do_pe(false))
    });
    if let Some((t, _)) = marca {
        return Some((t / c.duracao).rem_euclid(1.0));
    }
    const N: usize = 48;
    let (e, d) = (pe_do_modelo(m, true)?, pe_do_modelo(m, false)?);
    let alturas: Vec<(f32, f32)> = (0..N)
        .map(|k| {
            let mut p = PoseLocal::repouso(m);
            visual::amostrar_clipe(c, c.duracao * k as f32 / N as f32, true, &mut p);
            let g = globais(m, &p);
            (g[e].w_axis.y, g[d].w_axis.y)
        })
        .collect();
    let pousa = |h: &dyn Fn(usize) -> f32| {
        let (min, max) = (0..N).fold((f32::MAX, f32::MIN), |(a, b), k| (a.min(h(k)), b.max(h(k))));
        if max - min < 0.01 * (m.limites.max.y - m.limites.min.y) {
            return None;
        }
        // a partir do ponto mais alto, a primeira vez que chega ao chão
        let alto = (0..N).max_by(|a, b| h(*a).total_cmp(&h(*b)))?;
        let chao = min + 0.12 * (max - min);
        (1..N)
            .find(|k| h((alto + k) % N) <= chao)
            .map(|k| ((alto + k) % N) as f32 / N as f32)
    };
    let (e, d) = (pousa(&|k| alturas[k].0)?, pousa(&|k| alturas[k].1)?);
    // os pés se alternam
    let meio = (d - e).rem_euclid(1.0);
    (0.3..=0.7).contains(&meio).then_some(e)
}

fn esquerdo(n: &str) -> bool {
    n.contains("left")
        || n.contains("esq")
        || n.ends_with("_e")
        || n.ends_with("_l")
        || n.ends_with(".l")
}

fn direito(n: &str) -> bool {
    n.contains("right")
        || n.contains("dir")
        || n.ends_with("_d")
        || n.ends_with("_r")
        || n.ends_with(".r")
}

/// Desce o quadril e dobra os joelhos, com os pés onde estavam. `fundo` é 0..1. Sem coxa, canela e pé dos dois lados
/// ligados ao mesmo quadril, a pose fica como está.
pub(super) fn dobrar_joelhos(m: &Modelo, pose: &mut PoseLocal, fundo: f32) {
    let pai = |k: usize| m.nos[k].pai.map(|p| p as usize);
    let perna = |e: bool| {
        let pe = pe_do_modelo(m, e)?;
        let canela = pai(pe)?;
        let coxa = pai(canela)?;
        Some((pai(coxa)?, coxa, canela, pe))
    };
    let (Some(e), Some(d)) = (perna(true), perna(false)) else {
        return;
    };
    if e.0 != d.0 || fundo <= 0.0 {
        return;
    }
    let g = globais(m, pose);
    let rot = |k: usize| g[k].to_scale_rotation_translation().1;
    let lugar = |k: usize| g[k].w_axis.truncate();
    let quadril = e.0;
    let perna_l = lugar(e.1).distance(lugar(e.2)) + lugar(e.2).distance(lugar(e.3));
    let desce = Vec3::NEG_Y * (AGACHA * perna_l * fundo);
    let no_pai = pai(quadril).map_or(desce, |p| g[p].inverse().transform_vector3(desce));
    pose.nos[quadril].translation += no_pai;
    for (_, coxa, canela, pe) in [e, d] {
        let (c, j, p) = (lugar(coxa), lugar(canela), lugar(pe));
        let (a, b) = (c.distance(j), j.distance(p));
        if a < 1e-4 || b < 1e-4 {
            continue;
        }
        let novo_c = c + desce;
        let reta = p - novo_c;
        let l = reta.length().clamp((a - b).abs() + 1e-4, a + b - 1e-4);
        let rumo = reta.normalize_or(Vec3::NEG_Y);
        // o joelho dobra para onde já apontava, ou para a frente do modelo
        let frente = j - c + Vec3::NEG_Z * (0.05 * a);
        let lado = (frente - rumo * frente.dot(rumo)).normalize_or(Vec3::NEG_Z);
        let cos = ((a * a + l * l - b * b) / (2.0 * a * l)).clamp(-1.0, 1.0);
        let novo_j = novo_c + (rumo * cos + lado * (1.0 - cos * cos).sqrt()) * a;
        let novo_p = novo_c + rumo * l;
        let gira = |de: Vec3, para: Vec3| {
            Quat::from_rotation_arc(de.normalize_or(Vec3::NEG_Y), para.normalize_or(Vec3::NEG_Y))
        };
        let q_coxa = gira(j - c, novo_j - novo_c) * rot(coxa);
        let q_canela = gira(p - j, novo_p - novo_j) * rot(canela);
        pose.nos[coxa].rotation = (rot(quadril).inverse() * q_coxa).normalize();
        pose.nos[canela].rotation = (q_coxa.inverse() * q_canela).normalize();
        pose.nos[pe].rotation = (q_canela.inverse() * rot(pe)).normalize();
    }
}

/// Nó do pé de um lado, pelo nome.
pub fn pe_do_modelo(m: &Modelo, do_esquerdo: bool) -> Option<usize> {
    m.nos.iter().position(|n| {
        let n = n.nome.to_lowercase();
        let pe = n.starts_with("pe_") || n.starts_with("pe.") || n.contains("foot");
        pe && if do_esquerdo {
            esquerdo(&n)
        } else {
            direito(&n)
        }
    })
}

/// Matriz de cada nó no espaço do modelo.
pub(super) fn globais(m: &Modelo, pose: &PoseLocal) -> Vec<Mat4> {
    let mut v: Vec<Mat4> = Vec::with_capacity(m.nos.len());
    for (i, no) in m.nos.iter().enumerate() {
        let t = pose.nos.get(i).copied().unwrap_or(no.local);
        let q = if t.rotation.length_squared() > 0.0 {
            t.rotation
        } else {
            Quat::IDENTITY
        };
        let local = Mat4::from_scale_rotation_translation(t.scale, q, t.translation);
        let pai = no.pai.and_then(|p| v.get(p as usize)).copied();
        v.push(pai.map_or(local, |p| p * local));
    }
    v
}

/// Gira o nó de uma roda e põe o centro dele na altura `y` do espaço do modelo: a mesma da roda física, para
/// o pneu desenhado não afundar nem flutuar.
pub(super) fn aplicar_roda(
    pose: &mut PoseLocal,
    m: &Modelo,
    no: &str,
    r: &rigid::EstadoRoda,
    y: f32,
    d2: bool,
) {
    let Some(k) = m.no(no) else {
        return;
    };
    let repouso = m.nos[k].local;
    // frente -Z: rolar para a frente gira em torno de -X (em 2D, frente +X e giro em -Z)
    let rolagem = if d2 {
        Quat::from_rotation_z(-r.giro)
    } else {
        Quat::from_rotation_x(-r.giro)
    };
    // o pai pode estar deslocado, girado ou em escala
    let repouso_global = globais(m, &PoseLocal::repouso(m))[k];
    let sobe = Vec3::Y * (y - repouso_global.w_axis.y);
    let sobe = match m.nos[k].pai {
        Some(p) => globais(m, &PoseLocal::repouso(m))[p as usize]
            .inverse()
            .transform_vector3(sobe),
        None => sobe,
    };
    if let Some(t) = pose.nos.get_mut(k) {
        t.rotation = Quat::from_rotation_y(-r.direcao) * rolagem * repouso.rotation;
        t.translation = repouso.translation + sobe;
    }
}
