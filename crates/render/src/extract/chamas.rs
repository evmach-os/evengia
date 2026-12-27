//! Chamas do quadro: quem arde vira focos, os focos vizinhos viram um volume só, e o volume guarda por onde o gás que
//! queima passa.
//!
//! A potência é a que a simulação gastou ([`ParticulasQuadro::chamas`]). Do volume sai um campo pequeno, montado de
//! baixo para cima: a cada camada o gás anda com o vento, se junta ao do lado, espalha um pouco e queima, até acabar na
//! altura que a potência dá. O shader marcha por esse campo e tira dele as línguas de fogo (`chama.wgsl`).
//!
//! Fogo largo é dividido em blocos fixos no mundo, maiores ao longe. Cada bloco conta também os focos da beira dos
//! vizinhos, e por isso as línguas continuam de um para o outro.

use super::ar_do_fogo::{ArCena, Ares, Quer};
use super::cor;
use crate::hibridos::{FormaLuz, LuzCena};
use crate::scene::{ParticleKind, RenderParticle};
use glam::{Vec2, Vec3};
use materials::{ChamaDef, MaterialRegistry};
use rayon::prelude::*;
use sim_core::{Aabb, Dim, ParticleFlags};
use std::collections::BTreeMap;
use std::sync::Arc;
use world::quadro::{InstanciaEmissor, ParticulasQuadro, QuadroMundo, QuadroPar};

/// Células do campo de um volume (x, y, z).
pub const CAMPO: [usize; 3] = [24, 40, 24];
/// Volumes por quadro, no máximo: os que mais aparecem ganham.
pub const VOLUMES_MAX: usize = 24;
/// Chamas que iluminam a cena, no máximo.
const LUZES_DE_CHAMA: usize = 8;
/// Focos a menos que isto são o mesmo fogo, m.
const LIGA: f32 = 1.0;
/// Lado do menor bloco de um fogo largo, m, e a distância até a qual ele vale.
const BLOCO: f32 = 5.0;
const BLOCO_ATE: f32 = 30.0;
/// Tempo para a chama crescer e para sumir, s.
const CRESCE_S: f32 = 0.35;
const SOME_S: f32 = 0.5;
/// Tamanho da língua, em alturas da chama.
pub(crate) const LINGUA: f32 = 0.2;
/// Tempo em que quem foi apagado com água solta vapor, s, e quantos ao mesmo tempo.
const VAPOR_S: f64 = 2.6;
const VAPORES: usize = 120;
/// Foco mais fraco que isto não aparece, W.
const FRACO_W: f32 = 4.0;

/// Cores e jeito da chama de um combustível (linear).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PerfilChama {
    /// Miolo.
    pub miolo: Vec3,
    /// Borda e pontas.
    pub borda: Vec3,
    /// Pé.
    pub base: Vec3,
    /// Parte da altura com a cor do pé.
    pub pe: f32,
    /// Luz em relação à chama de madeira.
    pub brilho: f32,
    /// Altura em relação à que a potência dá.
    pub altura: f32,
    /// Fagulhas em relação às de madeira.
    pub fagulhas: f32,
}

impl PerfilChama {
    fn de(d: &ChamaDef) -> Self {
        Self {
            miolo: cor(d.miolo, true),
            borda: cor(d.borda, true),
            base: cor(d.base, true),
            pe: d.pe,
            brilho: d.brilho,
            altura: d.altura,
            fagulhas: d.fagulhas,
        }
    }
}

/// Um volume de chama da cena.
#[derive(Clone, Debug, PartialEq)]
pub struct ChamaCena {
    /// Canto mínimo do campo, m.
    pub origem: Vec3,
    /// Lado da célula do campo, m.
    pub celula: f32,
    /// Parte do campo que este volume desenha.
    pub caixa: Aabb,
    /// Por célula, x primeiro, depois y e z: quanto gás passa ali e quanto dele ainda não queimou (0..255).
    pub campo: Arc<Vec<[u8; 2]>>,
    /// Altura da chama, m.
    pub altura: f32,
    /// Potência na tela, kW.
    pub potencia_kw: f32,
    /// Quanto a chama anda de lado por metro que sobe.
    pub inclina: Vec2,
    /// Cores.
    pub perfil: PerfilChama,
    /// 0..1: entrada e saída graduais no teto de volumes.
    pub peso: f32,
    /// Ar próprio, nos fogos próximos.
    pub ar: Option<ArCena>,
}

#[derive(Clone, Copy, Debug)]
struct Foco {
    pos: Vec3,
    /// Potência na tela e a da simulação, W.
    w: f32,
    alvo: f32,
    raio: f32,
    /// Maior potência que já teve na tela, W.
    pico: f32,
    /// Parte do pico abaixo da qual só há brasa.
    vira: f32,
    /// Parte do calor que já é de brasa.
    carvao: f32,
    perfil: u16,
}

/// Estado entre quadros.
#[derive(Debug, Default)]
pub(super) struct Chamas {
    chave: Option<u64>,
    perfis: Vec<PerfilChama>,
    /// Perfil e ponto em que vira carvão, por material.
    de_material: Vec<(u16, f32)>,
    brasa: u16,
    focos: BTreeMap<u64, Foco>,
    /// Onde a água apagou o fogo, e quando.
    vapores: Vec<(Vec3, f64)>,
    sessao: u64,
    tempo_s: f64,
    /// Última publicação montada: na tela mais rápida que a física, os volumes dela valem de novo.
    numero: u64,
    prontos: Vec<ChamaCena>,
    ares: Ares,
}

impl Chamas {
    fn materiais(&mut self, reg: &MaterialRegistry, revisao: u64) {
        if self.chave == Some(revisao) {
            return;
        }
        self.chave = Some(revisao);
        self.perfis.clear();
        self.de_material.clear();
        for d in reg.defs() {
            let p = PerfilChama::de(&d.chama);
            let k = self.perfis.iter().position(|x| *x == p).unwrap_or_else(|| {
                self.perfis.push(p);
                self.perfis.len() - 1
            });
            self.de_material.push((k as u16, d.chama.carvao));
        }
        self.brasa = (reg.try_id("brasa")).map_or(0, |i| self.de_material[i.index()].0);
    }

    /// Preenche `saida` e acrescenta as luzes das chamas mais fortes.
    pub(super) fn quadro(
        &mut self,
        par: &QuadroPar,
        alpha: f32,
        olho: Option<Vec3>,
        com_ar: bool,
        saida: &mut Vec<ChamaCena>,
        luzes: &mut Vec<LuzCena>,
    ) {
        saida.clear();
        let q = &*par.atual;
        let emissores = || (q.emissores.iter()).filter_map(|e| Some((e, chama_do_emissor(q, e)?)));
        let ardem = !q.particulas.chamas.is_empty()
            || emissores().next().is_some()
            || q.reduzidas.iter().any(|r| !r.particulas.chamas.is_empty());
        if q.dim != Dim::D3 || (!ardem && self.focos.is_empty() && self.vapores.is_empty()) {
            self.tempo_s = q.tempo_s;
            return;
        }
        self.materiais(&q.materiais, q.materiais.revisao);
        if self.sessao != q.sessao {
            self.sessao = q.sessao;
            self.focos.clear();
            self.vapores.clear();
            self.ares.limpar();
        }
        let t = q.tempo_s + f64::from(alpha - 1.0) * f64::from(q.dt);
        if self.numero == q.numero {
            saida.clone_from(&self.prontos);
            iluminar(saida, t, luzes);
            return;
        }
        self.numero = q.numero;
        let passou = (q.tempo_s - self.tempo_s).max(0.0) as f32;
        self.tempo_s = q.tempo_s;
        self.apagados(q);
        self.focos.values_mut().for_each(|f| f.alvo = 0.0);
        self.receber(0, &q.particulas, |i| par.particula(i, alpha));
        for r in &q.reduzidas {
            let c = r.centro;
            let lugar =
                (c.x.to_bits().rotate_left(11) ^ c.z.to_bits().rotate_left(3) ^ c.y.to_bits()) | 1;
            self.receber(lugar, &r.particulas, |i| r.posicao(i as usize, alpha));
        }
        for (e, (material, kw)) in emissores() {
            let m = (q.materiais.try_id(material)).map_or(0, |i| i.index());
            // no disco em que o emissor solta partículas, com lugares desiguais
            for j in 0..FOCOS_DO_EMISSOR {
                let (r, a) = (
                    ((j as f32 + 0.5) / FOCOS_DO_EMISSOR as f32).sqrt(),
                    j as f32 * 2.4,
                );
                let lado = Vec3::new(a.cos(), 0.0, a.sin()) * r * e.def.raio;
                let w = potencia_da_tela(kw) * 1000.0 / FOCOS_DO_EMISSOR as f32;
                let f = Foco {
                    pos: e.pose.translation + e.pose.rotation * lado + Vec3::Y * 0.03,
                    w: 0.0,
                    alvo: 0.0,
                    raio: 0.05,
                    pico: 0.0,
                    vira: 0.0,
                    carvao: 0.0,
                    perfil: self.de_material[m].0,
                };
                let chave = 2u64 << 32 | u64::from(e.entidade) << 4 | u64::from(j);
                let foco = self.focos.entry(chave).or_insert(f);
                (foco.pos, foco.alvo, foco.perfil) = (f.pos, w, f.perfil);
            }
        }
        let (sobe, some) = (
            1.0 - (-passou / CRESCE_S).exp(),
            1.0 - (-passou / SOME_S).exp(),
        );
        self.focos.retain(|_, f| {
            f.w += (f.alvo - f.w) * if f.alvo > f.w { sobe } else { some };
            // segue o calor de agora; quem está apagando some com a cor que tinha
            if f.alvo > 0.0 {
                f.pico = f.pico.max(f.w);
                f.carvao = parte_de_brasa(f.w / f.pico.max(1e-6), f.vira);
            }
            f.w > FRACO_W || f.alvo > 0.0
        });
        let olho = olho.unwrap_or(Vec3::splat(1.0e6));
        let mut pedidos = Vec::new();
        for perfil in 0..self.perfis.len() as u16 {
            let focos: Vec<(Vec3, f32)> = (self.focos.values())
                .filter_map(|f| {
                    let w = if perfil == f.perfil {
                        f.w * (1.0 - f.carvao)
                    } else {
                        0.0
                    } + if perfil == self.brasa {
                        f.w * f.carvao
                    } else {
                        0.0
                    };
                    (w > FRACO_W).then_some((f.pos, w))
                })
                .collect();
            if !focos.is_empty() {
                repartir(&focos, perfil, olho, q, &mut pedidos);
            }
        }
        escolher(&mut pedidos);
        let (perfis, brasa) = (&self.perfis, self.brasa);
        crate::tarefas::no_quadro(|| {
            pedidos
                .par_iter()
                .map(|p| montar(p, perfis[p.perfil as usize], p.perfil == brasa))
                .collect_into_vec(saida);
        });
        // os fogos próximos ganham ar; a chama fraca e azul do carvão fica com o campo parado
        let quer: Vec<Quer> = (pedidos.iter().enumerate())
            .filter(|_| com_ar)
            .filter(|(k, p)| p.bloco.is_none() && saida[*k].perfil.brilho > 0.05 && p.peso >= 1.0)
            .filter(|(_, p)| p.perfil != self.brasa)
            .map(|(k, p)| Quer {
                chama: k,
                perfil: p.perfil,
                fogo: p.limites,
                vento: Vec3::new(p.vento.x, 0.0, p.vento.y),
                perto: distancia(&p.limites, olho),
                visto: p.visto,
            })
            .collect();
        let focos = &self.focos;
        let ardem = |perfil: u16| {
            (focos.values())
                .filter(|f| f.perfil == perfil && f.carvao < 1.0)
                .map(|f| (f.pos, f.raio, f.w * (1.0 - f.carvao)))
                .collect()
        };
        self.ares.dar(&quer, saida, &ardem, q, passou);
        self.prontos.clone_from(saida);
        iluminar(saida, t, luzes);
    }

    /// Quem ardia, continua inteiro e ainda está quente foi apagado pela água: quem esfria sozinho apaga frio.
    fn apagados(&mut self, q: &QuadroMundo) {
        self.vapores.retain(|v| q.tempo_s - v.1 < VAPOR_S);
        let p = &q.particulas;
        for (&k, f) in self.focos.range(..1u64 << 32) {
            let i = k as usize;
            if f.alvo <= 0.0 || !p.viva(k as u32) || p.sinais[i].contains(ParticleFlags::BURNING) {
                continue;
            }
            let ignicao = q.materiais.get(p.material[i]).physics.ignition_point;
            if p.temperatura[i] > ignicao - 95.0 && self.vapores.len() < VAPORES {
                self.vapores.push((f.pos, q.tempo_s));
            }
        }
    }

    /// O vapor de quem a água apagou: sobe, abre e some.
    pub(super) fn vapor(&self, tempo_s: f64, saida: &mut Vec<RenderParticle>) {
        // muitos juntos já fazem uma nuvem: cada um tapa menos
        let ralo = 0.4 / (1.0 + self.vapores.len() as f32 / 6.0);
        for (k, &(onde, desde)) in self.vapores.iter().enumerate() {
            for j in 0..3 {
                let u = ((tempo_s - desde) as f32 - 0.35 * j as f32) / (VAPOR_S as f32 - 0.7);
                if !(0.0..1.0).contains(&u) {
                    continue;
                }
                let giro = (k * 3 + j) as f32 * 2.4;
                let lado = Vec3::new(giro.cos(), 0.0, giro.sin()) * (0.05 + 0.25 * u);
                let mut p = RenderParticle::new(
                    onde + lado + Vec3::Y * (0.1 + 1.5 * u.sqrt()),
                    0.12 + 0.38 * u,
                    [0.85, 0.87, 0.9, 1.0],
                    ParticleKind::Gas,
                );
                p.material.opacity = ralo * (1.0 - u) * (u * 8.0).min(1.0);
                saida.push(p);
            }
        }
    }

    fn receber(&mut self, lugar: u32, p: &ParticulasQuadro, pos: impl Fn(u32) -> Vec3) {
        for &(i, w) in &p.chamas {
            let k = i as usize;
            let Some(&(perfil, vira)) = p
                .material
                .get(k)
                .and_then(|m| self.de_material.get(m.index()))
            else {
                continue;
            };
            let f = (self.focos.entry(u64::from(lugar) << 32 | u64::from(i))).or_insert(Foco {
                pos: Vec3::ZERO,
                w: 0.0,
                alvo: 0.0,
                raio: 0.05,
                pico: 0.0,
                vira,
                carvao: 0.0,
                perfil,
            });
            (f.pos, f.alvo, f.vira, f.perfil) = (pos(i), w, vira, perfil);
            f.raio = p.raio[k];
        }
    }
}

/// Volume a montar.
#[derive(Debug)]
struct Pedido {
    focos: Arc<Vec<(Vec3, f32)>>,
    perfil: u16,
    /// Focos que ele desenha; os de fora, perto da beira, só contam no campo.
    limites: Aabb,
    /// Bloco do mundo a que o desenho se limita, se o fogo foi dividido.
    bloco: Option<(Vec2, Vec2)>,
    altura: f32,
    /// Potência por área que dá a chama cheia, W/m².
    cheia: f32,
    vento: Vec2,
    visto: f32,
    peso: f32,
}

/// Potência que a chama mostra, kW. No jogo a madeira queima em minutos o que levaria horas, e solta o calor de uma vez:
/// a chama verdadeira dele cobriria a cena.
fn potencia_na_tela(kw: f32) -> f32 {
    0.3 * kw.max(0.0).powf(0.7)
}

/// Quanto do calor já é de brasa, para quem solta a parte `resta` do maior calor que já soltou.
fn parte_de_brasa(resta: f32, vira: f32) -> f32 {
    if vira <= 0.0 {
        return 0.0;
    }
    ((vira - resta) / (0.5 * vira) + 0.5).clamp(0.0, 1.0)
}

/// O contrário de [`potencia_na_tela`].
fn potencia_da_tela(kw: f32) -> f32 {
    (kw.max(0.0) / 0.3).powf(1.0 / 0.7)
}

/// Focos com que um emissor marcado como chama entra na conta.
const FOCOS_DO_EMISSOR: u32 = 9;

/// Material e potência (kW) do emissor ligado com a etiqueta `chama:material` ou `chama:material:kW`.
pub(super) fn chama_do_emissor<'a>(
    q: &'a QuadroMundo,
    e: &InstanciaEmissor,
) -> Option<(&'a str, f32)> {
    if !e.ativo {
        return None;
    }
    let tags = &q.entidades.lista.get(e.entidade as usize)?.tags;
    let mut t = tags
        .iter()
        .find_map(|t| t.strip_prefix("chama:"))?
        .split(':');
    let material = t.next()?;
    let kw = t.next().and_then(|v| v.parse().ok()).unwrap_or(30.0);
    Some((material, kw))
}

/// Altura da chama de uma potência (kW na tela) que sai de um lugar de diâmetro `d`, m (Heskestad, com a largura
/// pesando menos: as línguas passam da altura média).
fn altura_da_chama(kw: f32, d: f32) -> f32 {
    let cheia = 0.34 * kw.max(0.0).powf(0.4);
    (cheia - 0.3 * d).max(0.5 * cheia)
}

/// Junta os focos ligados e divide os fogos largos.
fn repartir(
    focos: &[(Vec3, f32)],
    perfil: u16,
    olho: Vec3,
    q: &QuadroMundo,
    saida: &mut Vec<Pedido>,
) {
    let mut casas: BTreeMap<[i32; 3], Vec<u32>> = BTreeMap::new();
    for (k, (p, _)) in focos.iter().enumerate() {
        casas
            .entry((*p / LIGA).floor().as_ivec3().to_array())
            .or_default()
            .push(k as u32);
    }
    let mut vistas = std::collections::BTreeSet::new();
    let inicios: Vec<[i32; 3]> = casas.keys().copied().collect();
    let mut longe: BTreeMap<[i32; 3], Vec<(Vec3, f32)>> = BTreeMap::new();
    for c in inicios {
        if !vistas.insert(c) {
            continue;
        }
        let (mut pilha, mut fogo) = (vec![c], Vec::new());
        while let Some(c) = pilha.pop() {
            fogo.extend(casas[&c].iter().map(|&k| focos[k as usize]));
            for x in -1..=1 {
                for y in -1..=1 {
                    for z in -1..=1 {
                        let v = [c[0] + x, c[1] + y, c[2] + z];
                        if casas.contains_key(&v) && vistas.insert(v) {
                            pilha.push(v);
                        }
                    }
                }
            }
        }
        // de longe, os fogos do mesmo bloco são um só
        let perto = fogo
            .iter()
            .map(|f| f.0.distance(olho))
            .fold(f32::MAX, f32::min);
        if perto > 2.0 * BLOCO_ATE {
            let nivel = (perto / BLOCO_ATE).log2().floor();
            let c = (fogo[0].0 / (BLOCO * nivel.exp2())).floor().as_ivec3();
            let chave = [c.x, c.z, nivel as i32];
            longe.entry(chave).or_default().extend(fogo);
        } else {
            dividir_fogo(fogo, perfil, olho, q, saida);
        }
    }
    for (_, fogo) in longe {
        dividir_fogo(fogo, perfil, olho, q, saida);
    }
}

fn caixa_de(f: &[(Vec3, f32)]) -> Aabb {
    let mut b = Aabb::EMPTY;
    f.iter().for_each(|f| b.grow(f.0));
    b
}

fn dividir_fogo(
    fogo: Vec<(Vec3, f32)>,
    perfil: u16,
    olho: Vec3,
    q: &QuadroMundo,
    saida: &mut Vec<Pedido>,
) {
    let total: f32 = fogo.iter().map(|f| f.1).sum();
    let meio = fogo.iter().map(|f| f.0 * f.1).sum::<Vec3>() / total;
    let espalha: f32 = fogo
        .iter()
        .map(|(p, w)| (Vec2::new(p.x, p.z) - Vec2::new(meio.x, meio.z)).length_squared() * w)
        .sum::<f32>()
        / total;
    // disco de mesma largura; fogo largo não é uma chama só: vale a de um pedaço dele
    let d = 2.0 * (2.0 * espalha).sqrt() + 0.1;
    let area = std::f32::consts::FRAC_PI_4 * d * d;
    let parte = (12.0 / area).min(1.0);
    let altura = altura_da_chama(potencia_na_tela(total * parte / 1000.0), d * parte.sqrt());
    let v = q.clima.amostra(meio + Vec3::Y * altura * 0.5).vento;
    let mut p = Pedido {
        limites: caixa_de(&fogo),
        focos: Arc::new(fogo),
        perfil,
        bloco: None,
        altura,
        cheia: total / area,
        vento: Vec2::new(v.x, v.z),
        visto: 0.0,
        peso: 1.0,
    };
    let lado = p.limites.max - p.limites.min;
    let perto = distancia(&p.limites, olho);
    let largo = BLOCO * 1.4 * (perto / BLOCO_ATE).max(1.0);
    if lado.x.max(lado.z) <= largo {
        p.visto = quanto_aparece(total, perto);
        saida.push(p);
        return;
    }
    // blocos do maior para o menor, só até onde a distância pede
    let mut raiz = BLOCO;
    while raiz < lado.x.max(lado.z) {
        raiz *= 2.0;
    }
    let a = (p.limites.min / raiz).floor();
    let b = (p.limites.max / raiz).floor();
    for x in a.x as i32..=b.x as i32 {
        for z in a.z as i32..=b.z as i32 {
            bloco(&p, Vec2::new(x as f32, z as f32) * raiz, raiz, olho, saida);
        }
    }
}

fn bloco(p: &Pedido, canto: Vec2, lado: f32, olho: Vec3, saida: &mut Vec<Pedido>) {
    let fim = canto + Vec2::splat(lado);
    let dentro: Vec<(Vec3, f32)> = (p.focos.iter().copied())
        .filter(|(f, _)| f.x >= canto.x && f.z >= canto.y && f.x < fim.x && f.z < fim.y)
        .collect();
    if dentro.is_empty() {
        return;
    }
    let limites = caixa_de(&dentro);
    let perto = distancia(&limites, olho);
    if lado > BLOCO && perto < BLOCO_ATE * lado / BLOCO * 0.5 {
        let m = lado * 0.5;
        for d in [
            Vec2::ZERO,
            Vec2::new(m, 0.0),
            Vec2::new(0.0, m),
            Vec2::splat(m),
        ] {
            bloco(p, canto + d, m, olho, saida);
        }
        return;
    }
    // a chama passa da beira do bloco: a vizinhança que o alcança também conta
    let beira = 0.4 * p.altura + inclinacao(p).length() * p.altura;
    let focos = (p.focos.iter().copied())
        .filter(|(f, _)| {
            f.x >= canto.x - beira
                && f.z >= canto.y - beira
                && f.x < fim.x + beira
                && f.z < fim.y + beira
        })
        .collect();
    saida.push(Pedido {
        visto: quanto_aparece(dentro.iter().map(|f| f.1).sum(), perto),
        focos: Arc::new(focos),
        limites: Aabb::new(
            Vec3::new(canto.x, limites.min.y, canto.y),
            Vec3::new(fim.x, limites.max.y, fim.y),
        ),
        bloco: Some((canto, fim)),
        ..*p
    });
}

fn distancia(b: &Aabb, p: Vec3) -> f32 {
    p.clamp(b.min, b.max).distance(p)
}

fn quanto_aparece(w: f32, perto: f32) -> f32 {
    w.powf(0.8) / (perto + 1.0).powi(2)
}

/// Fica com os que mais aparecem; os do fim da lista entram e saem aos poucos.
fn escolher(p: &mut Vec<Pedido>) {
    p.sort_by(|a, b| b.visto.total_cmp(&a.visto));
    if p.len() > VOLUMES_MAX {
        let corte = p[VOLUMES_MAX].visto;
        p.truncate(VOLUMES_MAX);
        for x in p.iter_mut() {
            x.peso = ((x.visto / corte.max(1e-12) - 1.0) / 0.35).clamp(0.0, 1.0);
        }
        p.retain(|x| x.peso > 0.0);
    }
}

/// O vento deita a chama; a alta sobe mais depressa e deita menos.
fn inclinacao(p: &Pedido) -> Vec2 {
    let v = p.vento / (1.6 * (9.8 * p.altura.max(0.05)).sqrt());
    v / (1.0 + 0.45 * v.length())
}

/// Altura máxima da chama do carvão, m.
const LAMINA: f32 = 0.5;

fn montar(p: &Pedido, mut perfil: PerfilChama, carvao: bool) -> ChamaCena {
    let [nx, ny, nz] = CAMPO;
    let mut altura = (p.altura * perfil.altura).max(0.04);
    if carvao {
        // o azul é uma lâmina rente ao carvão: num paredão, somado de alto a baixo, viraria uma cortina
        altura = altura.min(LAMINA);
        let alto = (p.limites.max.y - p.limites.min.y).max(1e-3);
        perfil.brilho *= (0.7 * LAMINA / alto).clamp(0.1, 1.0);
    }
    let inclina = inclinacao(p);
    let folga = 0.12 * altura + 0.03;
    let desvio = inclina * altura * 1.2;
    let mut caixa = p.limites;
    if p.bloco.is_none() {
        caixa.min -= Vec3::new(folga - desvio.x.min(0.0), 0.0, folga - desvio.y.min(0.0));
        caixa.max += Vec3::new(folga + desvio.x.max(0.0), 0.0, folga + desvio.y.max(0.0));
    }
    caixa.min.y -= 0.06 * altura + 0.02;
    caixa.max.y += 1.3 * altura;
    let lado = caixa.max - caixa.min;
    // sobram duas células de cada lado: a beira do campo fica vazia
    let precisa = (lado.x.max(lado.z) / (nx - 5) as f32).max(lado.y / (ny - 5) as f32);
    let celula = ((precisa.log2() * 4.0).ceil() / 4.0).exp2();
    // o que sobra fica em volta, e a origem anda de célula em célula
    let sobra = Vec3::new((nx - 5) as f32, (ny - 5) as f32, (nz - 5) as f32) * celula - lado;
    let meio = Vec3::new(sobra.x * 0.5, 0.0, sobra.z * 0.5);
    let origem = (((caixa.min - meio) / celula).floor() - Vec3::splat(2.0)) * celula;
    let campo = campo_de(p, origem, celula, altura, inclina);
    let mut desenha = Aabb::new(
        origem + Vec3::splat(celula * 0.5),
        origem + Vec3::new(nx as f32, ny as f32, nz as f32) * celula - Vec3::splat(celula * 0.5),
    );
    // só onde há gás: cada pixel da caixa custa
    let (mut a, mut b) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
    for (k, _) in campo
        .iter()
        .enumerate()
        .filter(|(_, v)| v[0] > 3 && v[1] > 8)
    {
        let c = Vec3::new(
            (k % nx) as f32,
            ((k / nx) % ny) as f32,
            (k / (nx * ny)) as f32,
        );
        (a, b) = (a.min(c), b.max(c));
    }
    if a.x <= b.x {
        let folga = Vec3::splat(celula + LINGUA * altura * 0.3);
        desenha.min = desenha.min.max(origem + a * celula - folga);
        desenha.max = desenha.max.min(origem + (b + 1.0) * celula + folga);
    }
    if let Some((a, b)) = p.bloco {
        (desenha.min.x, desenha.min.z) = (a.x, a.y);
        (desenha.max.x, desenha.max.z) = (b.x, b.y);
    }
    ChamaCena {
        origem,
        celula,
        caixa: desenha,
        campo: Arc::new(campo),
        altura,
        potencia_kw: potencia_na_tela(p.focos.iter().map(|f| f.1).sum::<f32>() / 1000.0),
        inclina,
        perfil,
        peso: p.peso,
        ar: None,
    }
}

/// O gás que sobe, camada por camada.
fn campo_de(p: &Pedido, origem: Vec3, h: f32, altura: f32, inclina: Vec2) -> Vec<[u8; 2]> {
    let [nx, ny, nz] = CAMPO;
    let n = nx * nz;
    // cada foco cobre pelo menos o tamanho dele, para a fogueira de perto não virar pontinhos
    let raio = (0.07 / h).max(1.0);
    let mut fonte = vec![0f32; n * ny];
    for &(x, w) in p.focos.iter() {
        let g = (x - origem) / h - Vec3::splat(0.5);
        let (a, b) = ((g - raio).ceil().max(Vec3::ZERO), (g + raio).floor());
        let mut casas = [(0usize, 0f32); 125];
        let (mut k, mut soma) = (0, 0.0);
        for z in a.z as usize..=(b.z.max(0.0) as usize).min(nz - 1) {
            for y in a.y as usize..=(b.y.max(0.0) as usize).min(ny - 1) {
                for x in a.x as usize..=(b.x.max(0.0) as usize).min(nx - 1) {
                    let d = (Vec3::new(x as f32, y as f32, z as f32) - g).length() / (raio + 0.75);
                    let v = (1.0 - d * d).max(0.0);
                    if v > 0.0 && k < casas.len() {
                        casas[k] = (y * n + z * nx + x, v);
                        (k, soma) = (k + 1, soma + v);
                    }
                }
            }
        }
        for &(i, v) in &casas[..k] {
            fonte[i] += w * v / soma;
        }
    }
    let area = h * h;
    let mut gas = vec![0f32; n];
    let mut resta = vec![0f32; n];
    let (mut gas2, mut resta2) = (gas.clone(), resta.clone());
    let mut saida = vec![[0u8; 2]; n * ny];
    // retângulo com gás na camada de baixo (x0, x1, z0, z1), para não visitar o vazio
    let mut cheio = [nx, 0usize, nz, 0usize];
    let folga = 2 + inclina.abs().max_element().ceil() as usize;
    for y in 0..ny {
        let nasce = &fonte[y * n..(y + 1) * n];
        let mut alvo = [
            cheio[0].saturating_sub(folga),
            cheio[1] + folga,
            cheio[2].saturating_sub(folga),
            cheio[3] + folga,
        ];
        if cheio[0] > cheio[1] {
            alvo = [nx, 0, nz, 0];
        }
        for (k, _) in nasce.iter().enumerate().filter(|(_, f)| **f > 0.0) {
            let (x, z) = (k % nx, k / nx);
            alvo = [
                alvo[0].min(x),
                alvo[1].max(x),
                alvo[2].min(z),
                alvo[3].max(z),
            ];
        }
        gas2.fill(0.0);
        resta2.fill(0.0);
        cheio = [nx, 0, nz, 0];
        for z in alvo[2].max(1)..=alvo[3].min(nz - 2) {
            for x in alvo[0].max(1)..=alvo[1].min(nx - 2) {
                let k = z * nx + x;
                // o ar que entra dos lados empurra o gás para onde há mais dele
                let g = Vec2::new(gas[k + 1] - gas[k - 1], gas[k + nx] - gas[k - nx]);
                let puxa = 0.38 * g / (g.length() + 0.15 * gas[k] + 1e-6);
                let px = (x as f32 - inclina.x - puxa.x).clamp(1.0, (nx - 2) as f32 - 1e-3);
                let pz = (z as f32 - inclina.y - puxa.y).clamp(1.0, (nz - 2) as f32 - 1e-3);
                let (i, j) = (px as usize, pz as usize);
                let (fx, fz) = (px - i as f32, pz - j as f32);
                // de onde ele vem, já espalhado um pouco para os lados
                let c = j * nx + i;
                let cantos = [
                    (c, (1.0 - fx) * (1.0 - fz)),
                    (c + 1, fx * (1.0 - fz)),
                    (c + nx, (1.0 - fx) * fz),
                    (c + nx + 1, fx * fz),
                ];
                let (mut passa, mut sobra) = (0f32, 0f32);
                for (c, p) in cantos {
                    let lados = |v: &[f32]| {
                        0.6 * v[c] + 0.1 * (v[c - 1] + v[c + 1] + v[c - nx] + v[c + nx])
                    };
                    passa += p * lados(&gas);
                    sobra += p * lados(&resta);
                }
                let f = nasce[k];
                let g = passa + f;
                if g <= 1e-3 {
                    continue;
                }
                // onde passa menos gás a chama é mais baixa: o fogo termina em ponta
                let forte = (g / area / p.cheia).clamp(0.12, 1.0).powf(0.55);
                let r = (sobra - passa * h / (altura * forte)).max(0.0) + f;
                (gas2[k], resta2[k]) = (g, r);
                if r > 0.0 {
                    cheio = [
                        cheio[0].min(x),
                        cheio[1].max(x),
                        cheio[2].min(z),
                        cheio[3].max(z),
                    ];
                }
                let quanto = (g / area / (0.4 * p.cheia)).min(1.0);
                saida[z * nx * ny + y * nx + x] =
                    [(quanto * 255.0 + 0.5) as u8, (r / g * 255.0 + 0.5) as u8];
            }
        }
        std::mem::swap(&mut gas, &mut gas2);
        std::mem::swap(&mut resta, &mut resta2);
    }
    saida
}

/// Dentro da chama a fumaça ainda é o gás que queima: ela só aparece ao sair.
pub(super) fn esconder_na_chama(chamas: &[ChamaCena], p: &mut [RenderParticle]) {
    if chamas.is_empty() {
        return;
    }
    let [nx, ny, nz] = CAMPO;
    p.par_iter_mut()
        .with_min_len(4096)
        .filter(|p| p.kind == ParticleKind::Gas)
        .for_each(|p| {
            for c in chamas {
                let x = p.position;
                if x.cmplt(c.caixa.min).any() || x.cmpgt(c.caixa.max).any() {
                    continue;
                }
                let g = ((x - c.origem) / c.celula).max(Vec3::ZERO);
                let (i, j, k) = (g.x as usize, g.y as usize, g.z as usize);
                if i < nx && j < ny && k < nz {
                    let v = c.campo[(k * ny + j) * nx + i];
                    let chama = f32::from(v[0]) * f32::from(v[1]) / 65025.0;
                    p.material.opacity *= 1.0 - (chama * 5.0 * c.peso).min(1.0);
                }
            }
        });
}

/// As chamas mais fortes iluminam em volta, oscilando.
fn iluminar(chamas: &[ChamaCena], t: f64, luzes: &mut Vec<LuzCena>) {
    let mut v: Vec<&ChamaCena> = chamas.iter().filter(|c| c.perfil.brilho > 0.02).collect();
    let luz = |c: &ChamaCena| 2.0 * c.potencia_kw.powf(0.6) * c.perfil.brilho * c.peso;
    v.sort_by(|a, b| luz(b).total_cmp(&luz(a)));
    for c in v.into_iter().take(LUZES_DE_CHAMA) {
        let meio = (c.caixa.min + c.caixa.max) * 0.5;
        let fase = f64::from(meio.x) * 1.7 + f64::from(meio.z) * 2.3;
        // sopros de cerca de 1,5 Hz por metro, com dois tremores que nunca batem juntos
        let f = f64::from(1.5 / c.altura.clamp(0.08, 6.0).sqrt()) * std::f64::consts::TAU;
        let onda = |k: f64, a: f64| (t * f * k + fase * a).sin() as f32;
        let treme = 0.10 * onda(1.0, 1.0) + 0.07 * onda(1.93, 2.1) + 0.05 * onda(4.37, 0.7);
        let anda = Vec3::new(onda(0.83, 3.0), onda(1.31, 1.3), onda(1.07, 2.6)) * 0.05 * c.altura;
        let sobe = c.altura * 0.35;
        let p = c.perfil;
        luzes.push(LuzCena {
            forma: FormaLuz::Ponto,
            posicao: Vec3::new(
                meio.x + c.inclina.x * sobe,
                c.caixa.min.y + c.altura * 0.06 + 0.02 + sobe,
                meio.z + c.inclina.y * sobe,
            ) + anda
                + c.ar.as_ref().map_or(Vec3::ZERO, |a| a.afasta),
            cor: p.miolo.lerp(p.borda, 0.55).lerp(p.base, p.pe),
            intensidade: luz(c) * (1.0 + treme),
            alcance: (3.0 + 5.0 * c.altura).min(45.0),
            sombras: false,
            ..LuzCena::default()
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pedido(focos: Vec<(Vec3, f32)>, vento: Vec2) -> Pedido {
        let total: f32 = focos.iter().map(|f| f.1).sum();
        let b = caixa_de(&focos);
        let lado = b.max - b.min + Vec3::splat(0.2);
        let area = lado.x * lado.z;
        Pedido {
            limites: caixa_de(&focos),
            focos: Arc::new(focos),
            perfil: 0,
            bloco: None,
            altura: altura_da_chama(potencia_na_tela(total / 1000.0), area.sqrt()),
            cheia: total / area,
            vento,
            visto: 1.0,
            peso: 1.0,
        }
    }

    /// Até onde o gás ainda queima, m, e quanto a metade da altura está para +x em relação ao pé, m.
    fn medida(c: &ChamaCena) -> (f32, f32) {
        let [nx, ny, _] = CAMPO;
        let alto = |k: usize| c.origem.y + ((k / nx) % ny) as f32 * c.celula;
        let peso = |v: &[u8; 2]| f32::from(v[0]) * f32::from(v[1]);
        let topo = (c.campo.iter().enumerate())
            .filter(|(_, v)| peso(v) > 2000.0)
            .map(|(k, _)| alto(k))
            .fold(0.0, f32::max);
        let centro = |de: f32| {
            let (mut lado, mut soma) = (0f32, 0f32);
            for (k, v) in c.campo.iter().enumerate() {
                if (alto(k) - de).abs() <= c.celula {
                    lado += peso(v) * ((k % nx) as f32 + 0.5) * c.celula;
                    soma += peso(v);
                }
            }
            lado / soma.max(1e-6)
        };
        (topo, centro(0.5 * c.altura) - centro(0.0))
    }

    fn perfil() -> PerfilChama {
        PerfilChama::de(&ChamaDef::default())
    }

    #[test]
    fn chama_cresce_com_a_potencia_e_deita_com_o_vento() {
        let foco = |w: f32| vec![(Vec3::ZERO, w), (Vec3::X * 0.1, w)];
        let (a1, x1) = medida(&montar(&pedido(foco(5.0e3), Vec2::ZERO), perfil(), false));
        let (a2, _) = medida(&montar(&pedido(foco(800.0e3), Vec2::ZERO), perfil(), false));
        let (_, x3) = medida(&montar(
            &pedido(foco(5.0e3), Vec2::X * 4.0),
            perfil(),
            false,
        ));
        assert!(a1 > 0.15 && a2 > 1.8 * a1, "alturas {a1} e {a2}");
        assert!(x1.abs() < 0.03, "sem vento, desvio de {x1}");
        // 4 m/s deitam esta chama 0,88 m por metro; o fogo do lado do vento ainda puxa um pouco de volta
        let c = montar(&pedido(foco(5.0e3), Vec2::X * 4.0), perfil(), false);
        let devia = 0.5 * c.altura * c.inclina.x;
        assert!(
            x3 > 0.6 * devia,
            "com vento, desvio de {x3}, e devia {devia}"
        );
    }

    #[test]
    fn so_vira_brasa_quem_solta_pouco_calor() {
        // quase todo o calor: chama inteira, por mais queimado que esteja
        assert_eq!(parte_de_brasa(0.9, 0.35), 0.0);
        assert_eq!(parte_de_brasa(0.6, 0.35), 0.0);
        assert!((parte_de_brasa(0.35, 0.35) - 0.5).abs() < 1e-5);
        assert_eq!(parte_de_brasa(0.1, 0.35), 1.0);
        // sem a passagem, nunca
        assert_eq!(parte_de_brasa(0.0, 0.0), 0.0);
    }

    #[test]
    fn a_chama_afina_para_cima() {
        let focos = (0..21)
            .flat_map(|k| (0..21).map(move |j| (Vec3::new(k as f32, 0.0, j as f32) * 0.05, 5.0e3)));
        let c = montar(&pedido(focos.collect(), Vec2::ZERO), perfil(), false);
        let [nx, ny, nz] = CAMPO;
        // células em que ainda passa gás, na altura dada
        let largura = |h: f32| {
            let y = ((h * c.altura - c.origem.y) / c.celula) as usize;
            (0..nx * nz)
                .filter(|k| {
                    let v = c.campo[(k / nx) * nx * ny + y * nx + k % nx];
                    u32::from(v[0]) * u32::from(v[1]) > 9000
                })
                .count()
        };
        let (pe, meio) = (largura(0.15), largura(0.6));
        assert!(meio * 10 < pe * 7, "no pé {pe} células, no meio {meio}");
    }

    #[test]
    fn a_beira_do_campo_fica_vazia() {
        let focos = (0..40)
            .map(|k| (Vec3::new(k as f32 * 0.05, 0.0, 0.0), 4.0e3))
            .collect();
        let c = montar(&pedido(focos, Vec2::new(3.0, 1.0)), perfil(), false);
        let [nx, ny, nz] = CAMPO;
        for (k, v) in c.campo.iter().enumerate() {
            let (x, y, z) = (k % nx, (k / nx) % ny, k / (nx * ny));
            if x == 0 || z == 0 || x == nx - 1 || z == nz - 1 {
                assert_eq!(v[0], 0);
            }
            if y == ny - 1 {
                assert!(v[1] < 30, "sobra gás no teto");
            }
        }
    }

    #[test]
    fn o_teto_de_volumes_solta_aos_poucos() {
        let mut v: Vec<Pedido> = (0..60)
            .map(|k| Pedido {
                visto: 1.0 + k as f32 * 0.1,
                ..pedido(vec![(Vec3::ZERO, 1e3)], Vec2::ZERO)
            })
            .collect();
        escolher(&mut v);
        assert!(v.len() <= VOLUMES_MAX);
        assert_eq!(v[0].peso, 1.0);
        assert!(v.last().is_some_and(|x| x.peso < 0.2));
    }
}
