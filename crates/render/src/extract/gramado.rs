//! Folhas do gramado em volta da câmera, em canteiros montados fora da thread do quadro.
//!
//! As folhas de um canteiro vêm em ordem sorteada: as primeiras `n` são sempre as mesmas, espalhadas por ele
//! todo. Longe desenha-se só o começo da lista, e cada folha cresce ou some aos poucos pelo lugar dela na
//! ordem ([`fracao`], a mesma conta em `gramado.wgsl`): não há troca de nível nem anel que ande com a câmera.

use super::estatico::pinturas;
use super::malhas::{fnv, oficina::Oficina};
use super::paisagem::{assinatura_dos_obstaculos, fator_do_clima, ocupado};
use crate::scene::RenderScene;
use glam::{Vec2, Vec3};
use sim_core::{Aabb, Collider, Heightfield};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use world::ext::memoria::BLOCO;
use world::ext::rio::Tracado;
use world::grama::{
    CANTOS, NoTriangulo, acaso, chao_desenhado, cobertura_do_material, degrau, fbm, grama_no_chao,
    no_triangulo, pcg,
};
use world::quadro::QuadroMundo;
use world::scene::{EspecieGrama, GramaDef};

type Canto = (i32, i32);

/// Quanto do gramado se desenha.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Vegetacao {
    /// Os tufos simples de antes.
    Simples,
    /// Pouca e perto.
    Baixa,
    /// Média.
    Media,
    /// Cheia.
    #[default]
    Alta,
    /// Cheia até mais longe.
    Ultra,
}

impl Vegetacao {
    /// Pelo nome usado nas opções e na linha de comando.
    pub fn por_nome(n: &str) -> Option<Self> {
        Some(match n.to_lowercase().as_str() {
            "simples" => Self::Simples,
            "baixa" => Self::Baixa,
            "media" | "média" => Self::Media,
            "alta" => Self::Alta,
            "ultra" => Self::Ultra,
            _ => return None,
        })
    }

    /// Folhas por m² aos pés da câmera, até onde ficam todas e alcance, m.
    fn medidas(self) -> (f32, f32, f32) {
        match self {
            Self::Simples => (0.0, 1.0, 0.0),
            Self::Baixa => (150.0, 4.5, 30.0),
            Self::Media => (340.0, 4.8, 44.0),
            Self::Alta => (620.0, 5.2, 60.0),
            Self::Ultra => (760.0, 7.0, 62.0),
        }
    }
}

/// Uma folha, como vai para a placa.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct Folha {
    /// Pé.
    pub pe: [f32; 3],
    /// Rumo (volta inteira), altura ([`ALTURA_MAX`]), largura ([`LARGURA_MAX`]) e curva.
    pub forma: [u8; 4],
    /// Cor da ponta (raiz quadrada) e quanto está seca.
    pub cor: [u8; 4],
    /// Cor do chão coberto (raiz quadrada) e lugar na ordem sorteada.
    pub chao: [u8; 4],
    /// Normal do terreno e fase no vento.
    pub normal: [i8; 4],
}

/// Altura e largura que valem 255, m. As mesmas de `gramado.wgsl`.
pub(crate) const ALTURA_MAX: f32 = 1.2;
pub(crate) const LARGURA_MAX: f32 = 0.02;

/// Folhas de um canteiro.
#[derive(Debug)]
pub(crate) struct Canteiro {
    pub folhas: Vec<Folha>,
    pub limites: Aabb,
    /// Parte da lista inteira que foi montada.
    pub parte: f32,
}

/// O gramado de um quadro.
#[derive(Clone, Debug)]
pub struct GramadoCena {
    pub(crate) canteiros: Arc<Vec<Arc<Canteiro>>>,
    /// Até onde ficam todas as folhas e alcance, m.
    pub(crate) cheio: f32,
    pub(crate) alcance: f32,
}

/// Parte das folhas que se vê a `d` metros. A mesma conta de `gramado.wgsl`.
pub(crate) fn fracao(d: f32, cheio: f32, alcance: f32) -> f32 {
    (cheio / d.max(cheio)).powf(1.5) * (1.0 - degrau(alcance * 0.6, alcance, d))
}

/// Parte da lista a desenhar quando `f` das folhas está inteira: a mais são as que ainda crescem ou já encolhem.
pub(crate) fn com_as_que_crescem(f: f32) -> f32 {
    (f * 1.36).min(1.0)
}

/// Aparência de uma espécie.
#[derive(Clone, Copy, Debug)]
struct Especie {
    altura: f32,
    largura: f32,
    /// Quanto a folha se dobra.
    curva: f32,
    /// Lado da malha de touceiras, m, e quanto as folhas se juntam nelas.
    touceira: (f32, f32),
    densidade: f32,
    verde: Vec3,
    seca: Vec3,
    /// Parte de folhas secas.
    secura: f32,
}

const GRAMADO: Especie = Especie {
    altura: 0.085,
    largura: 0.0045,
    curva: 0.35,
    touceira: (0.16, 0.15),
    densidade: 1.25,
    verde: Vec3::new(0.085, 0.17, 0.028),
    seca: Vec3::new(0.27, 0.24, 0.09),
    secura: 0.06,
};
const CAMPO: Especie = Especie {
    altura: 0.27,
    largura: 0.0065,
    curva: 0.55,
    touceira: (0.34, 0.45),
    densidade: 1.0,
    verde: Vec3::new(0.10, 0.165, 0.034),
    seca: Vec3::new(0.30, 0.255, 0.105),
    secura: 0.2,
};
const ALTO: Especie = Especie {
    altura: 0.55,
    largura: 0.0085,
    curva: 0.75,
    touceira: (0.55, 0.7),
    densidade: 0.9,
    verde: Vec3::new(0.085, 0.14, 0.032),
    seca: Vec3::new(0.32, 0.27, 0.12),
    secura: 0.26,
};
const SECO: Especie = Especie {
    altura: 0.34,
    largura: 0.005,
    curva: 0.6,
    touceira: (0.42, 0.65),
    densidade: 0.75,
    verde: Vec3::new(0.19, 0.185, 0.06),
    seca: Vec3::new(0.38, 0.31, 0.15),
    secura: 0.7,
};

impl Especie {
    fn entre(self, b: Self, t: f32) -> Self {
        let m = |x: f32, y: f32| x + (y - x) * t;
        Self {
            altura: m(self.altura, b.altura),
            largura: m(self.largura, b.largura),
            curva: m(self.curva, b.curva),
            // a malha de touceiras não muda no meio do campo: uma cortaria a outra
            touceira: (self.touceira.0, m(self.touceira.1, b.touceira.1)),
            densidade: m(self.densidade, b.densidade),
            verde: self.verde.lerp(b.verde, t),
            seca: self.seca.lerp(b.seca, t),
            secura: m(self.secura, b.secura),
        }
    }

    /// A espécie da cena no ponto. Sem escolha da cena, campo com manchas de capim alto, mais seco no clima seco.
    fn em(def: &GramaDef, p: Vec2, clima: f32) -> Self {
        let mancha = fbm(p * 0.055 + Vec2::new(31.7, 4.1), 3);
        let e = match def.especie {
            EspecieGrama::Gramado => GRAMADO,
            EspecieGrama::Campo => CAMPO,
            EspecieGrama::Alto => ALTO,
            EspecieGrama::Seco => SECO,
            EspecieGrama::Automatica => CAMPO
                .entre(ALTO, degrau(0.56, 0.72, mancha) * 0.8)
                .entre(SECO, 0.85 * (1.0 - degrau(0.15, 0.75, clima))),
        };
        let mut e = Self {
            densidade: e.densidade * def.densidade,
            ..e
        };
        if let Some(a) = def.altura {
            e.altura = a;
        }
        if let Some(c) = def.cor {
            e.verde = Vec3::from_array(c);
        }
        e
    }
}

/// Cor do chão coberto de capim, a mesma de `com_capim(cor_do_chao(...))` no shader do terreno.
fn chao_coberto(base: Vec3, p: Vec2, verde: f32) -> Vec3 {
    let grande = fbm(p * 0.021 + Vec2::new(3.1, 8.4), 3);
    let medio = fbm(p * 0.47, 3);
    let c = base
        * (0.62 + 0.75 * grande)
        * (0.78 + 0.44 * medio)
        * Vec3::new(0.92, 0.98, 1.05).lerp(Vec3::new(1.1, 1.02, 0.88), grande);
    let capim = Vec3::new(0.075, 0.12, 0.028).lerp(Vec3::new(0.17, 0.18, 0.06), grande)
        * (0.775 + 0.5 * medio);
    let ja_verde = degrau(1.15, 1.6, c.y / c.x.max(1e-3));
    c.lerp(capim.lerp(c, ja_verde * 0.85), verde * 0.92)
}

fn em_raiz(c: Vec3) -> [u8; 3] {
    c.to_array()
        .map(|x| (x.clamp(0.0, 1.0).sqrt() * 255.0).round() as u8)
}

/// Cobertura nos cantos das células do terreno debaixo de um canteiro.
struct Pintado {
    ini: (i64, i64),
    largura: i64,
    coberturas: Vec<f32>,
}

impl Pintado {
    /// Cobertura no ponto, com a borda irregular que o shader do terreno desenha entre dois materiais.
    fn em(&self, p: Vec2, (c, w): &NoTriangulo) -> f32 {
        let canto = |(dx, dz): &(i64, i64)| {
            let (x, z) = (c.0 + dx - self.ini.0, c.1 + dz - self.ini.1);
            let i = z.max(0) * self.largura + x.clamp(0, self.largura - 1);
            self.coberturas.get(i as usize).copied().unwrap_or(0.0)
        };
        let m: f32 = CANTOS.iter().zip(w).map(|(d, w)| canto(d) * w).sum();
        if m <= 0.001 || m >= 0.999 {
            return m;
        }
        degrau(0.42, 0.58, m + (fbm(p * 1.4, 4) - 0.5) * 0.7)
    }
}

/// Estrada e terreiro de terra batida têm a cor do chão, mas não folhas.
fn cobertura_de_folhas(nome: &str) -> f32 {
    if nome.to_lowercase().contains("batid") {
        0.0
    } else {
        cobertura_do_material(nome)
    }
}

struct Pedido {
    canto: Canto,
    def: GramaDef,
    cobertura: f32,
    clima: f32,
    chao: [f32; 4],
    /// Cobertura nos cantos do terreno, onde uma pintura passa por aqui.
    pintado: Option<Pintado>,
    por_m2: f32,
    parte: f32,
    ocupado: Vec<Aabb>,
    rios: Vec<Tracado>,
}

/// Touceira mais perto do ponto: centro e semente dela. A malha é do mundo, não do canteiro.
fn touceira(p: Vec2, lado: f32) -> (Vec2, u32) {
    let c = (p / lado).floor();
    let mut melhor = (f32::MAX, p, 0);
    for z in -1..=1 {
        for x in -1..=1 {
            let q = (c.x as i32 + x, c.y as i32 + z);
            let s = pcg(q.0 as u32 ^ pcg((q.1 as u32).wrapping_add(77)));
            let meio =
                (Vec2::new(q.0 as f32, q.1 as f32) + Vec2::new(acaso(s), acaso(s ^ 5))) * lado;
            let d = meio.distance_squared(p);
            if d < melhor.0 {
                melhor = (d, meio, s);
            }
        }
    }
    (melhor.1, melhor.2)
}

fn montar(d: &Pedido, h: &Heightfield) -> Option<Canteiro> {
    let canto = Vec2::new(d.canto.0 as f32, d.canto.1 as f32) * BLOCO;
    let semente = pcg(d.canto.0 as u32 ^ pcg((d.canto.1 as u32).wrapping_add(9)));
    let base = Vec3::new(d.chao[0], d.chao[1], d.chao[2]);
    // a espécie mais densa manda na conta; as outras ficam com parte dos lugares
    let total = (d.por_m2 * 1.25 * d.def.densidade.max(0.0) * BLOCO * BLOCO) as u32;
    let monta = ((total as f32 * d.parte).ceil() as u32).min(total);
    let mut folhas = Vec::with_capacity(monta as usize);
    let (mut min, mut max) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for k in 0..monta {
        let s = semente.wrapping_add(k.wrapping_mul(0x9e37_79b9));
        let r = |j: u32| acaso(s ^ j.wrapping_mul(0x85eb_ca6b));
        let solto = canto + Vec2::new(r(1), r(2)) * BLOCO;
        let e = Especie::em(&d.def, solto, d.clima);
        if r(3) > e.densidade / (1.25 * d.def.densidade.max(1e-3)) {
            continue;
        }
        let (meio, st) = touceira(solto, e.touceira.0);
        // metade das folhas é a camada baixa, espalhada: é ela que tapa o chão entre as touceiras
        let baixa = r(14) < 0.48;
        let junta = if baixa {
            0.0
        } else {
            e.touceira.1 * (0.35 + 0.65 * r(4))
        };
        let p = solto.lerp(meio, junta);
        if !h.covers(p.x, p.y) {
            continue;
        }
        let onde = no_triangulo(h, p);
        let (y, normal) = chao_desenhado(h, &onde);
        let pintura = d.pintado.as_ref().map_or(1.0, |x| x.em(p, &onde));
        let forca = grama_no_chao(p, 1.0 - normal.y, d.cobertura * pintura);
        if forca < 0.12 + 0.75 * r(5) {
            continue;
        }
        let pe = Vec3::new(p.x, y - 0.008, p.y);
        // manchas de alguns metros, e o vigor de cada touceira dentro delas
        let mancha = 0.72 + 0.6 * degrau(0.3, 0.7, fbm(p * 0.33 + Vec2::splat(12.0), 2));
        let vigor = (0.62 + 0.62 * acaso(st ^ 11)) * mancha;
        let porte = if baixa {
            0.42 + 0.34 * r(6)
        } else {
            0.62 + 0.6 * r(6)
        };
        let alto = (e.altura * vigor * porte * (0.55 + 0.45 * forca)).clamp(0.045, ALTURA_MAX);
        let tapado = d.ocupado.iter().any(|b| {
            pe.x > b.min.x - 0.05
                && pe.x < b.max.x + 0.05
                && pe.z > b.min.z - 0.05
                && pe.z < b.max.z + 0.05
                && b.min.y < pe.y + alto
                && b.max.y > pe.y + 0.02
        });
        if tapado || d.rios.iter().any(|r| r.cobre(pe)) {
            continue;
        }
        // abre para fora da touceira, com um tanto de acaso
        let fora =
            (p - meio).normalize_or(Vec2::X) + Vec2::from_angle(r(7) * std::f32::consts::TAU) * 0.8;
        let giro = fora.y.atan2(fora.x).rem_euclid(std::f32::consts::TAU) / std::f32::consts::TAU;
        let seca = if r(8) < e.secura * (0.6 + 0.8 * acaso(st ^ 23)) {
            0.55 + 0.45 * r(9)
        } else {
            0.25 * r(9) * r(9)
        };
        // ao longe a folha some na touceira: o tom dela é o que ainda se vê, e ocupa vários pixels
        let tom_da_touceira = (0.8 + 0.4 * acaso(st ^ 31)) * (0.86 + 0.2 * mancha);
        let tom = 0.95 * tom_da_touceira + 0.18 * (r(10) - 0.5);
        let cor = e.verde.lerp(e.seca, seca) * tom;
        let u = |x: f32| (x.clamp(0.0, 1.0) * 255.0).round() as u8;
        let [cr, cg, cb] = em_raiz(cor);
        let [hr, hg, hb] = em_raiz(chao_coberto(base, p, forca) * tom_da_touceira);
        let n = (normal * 127.0).round();
        folhas.push(Folha {
            pe: pe.to_array(),
            forma: [
                (giro * 256.0) as u8,
                u(alto / ALTURA_MAX),
                u(e.largura
                    * (0.7 + 0.6 * r(11))
                    * if baixa { 1.15 } else { 1.0 }
                    * (alto / 0.14).sqrt().min(1.0)
                    / LARGURA_MAX),
                u(e.curva * (0.45 + 0.9 * r(12))),
            ],
            cor: [cr, cg, cb, u(seca)],
            chao: [hr, hg, hb, (k as f32 / total as f32 * 255.0) as u8],
            normal: [
                n.x as i8,
                n.y as i8,
                n.z as i8,
                (r(13) * 254.0 - 127.0) as i8,
            ],
        });
        min = min.min(pe);
        max = max.max(pe + Vec3::Y * alto);
    }
    (!folhas.is_empty()).then(|| Canteiro {
        folhas,
        limites: Aabb::new(
            min - Vec3::new(0.6, 0.02, 0.6),
            max + Vec3::new(0.6, 0.0, 0.6),
        ),
        parte: d.parte,
    })
}

/// Partes em que um canteiro é montado: guardar a lista inteira de longe gastaria memória à toa.
const PARTES: [f32; 4] = [1.0, 0.4, 0.15, 0.06];

fn parte_para(f: f32) -> f32 {
    PARTES
        .iter()
        .rev()
        .copied()
        .find(|p| *p >= f)
        .unwrap_or(1.0)
}

/// Montagens ao mesmo tempo. Uma leva uns milésimos, e o resultado só é colhido no quadro seguinte.
const EM_ANDAMENTO: usize = 32;

/// De que saiu um canteiro: a cena (terreno, pinturas, espécie), o que há em cima dele e a parte montada.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Origem {
    chave: u64,
    obstaculos: u64,
    parte: f32,
}

struct Guardado {
    folhas: Option<Arc<Canteiro>>,
    origem: Origem,
}

type Pronto = (Canto, Origem, Option<Canteiro>);

/// O que ocupa o chão de cada canteiro, e a assinatura disso.
type Ocupados = BTreeMap<Canto, (u64, Vec<Aabb>)>;

/// Canteiros em volta da câmera.
#[derive(Default)]
pub(super) struct Gramado {
    /// Mundo e quantidade: ao mudarem, o que está guardado não serve nem de provisório.
    de: (u64, Vegetacao),
    canteiros: BTreeMap<Canto, Guardado>,
    oficina: Oficina<Pronto>,
    pedidos: BTreeSet<Canto>,
    ocupados: Ocupados,
    /// Assinatura dos obstáculos da cena e canteiro da câmera de que saiu `ocupados`.
    ocupados_de: Option<(u64, Canto)>,
    na_fila: usize,
    /// A lista do último quadro e do que ela saiu: serve enquanto nada muda e a câmera está no mesmo meio metro.
    pronta: Option<(Situacao, Arc<Vec<Arc<Canteiro>>>)>,
}

/// Chave, obstáculos e câmera em passos de meio metro.
type Situacao = (u64, u64, [i32; 3]);

/// Reparte os obstáculos pelos canteiros a até `raio` do canteiro `aqui`.
fn repartir(caixas: &[Aabb], aqui: Canto, raio: i32) -> Ocupados {
    let mut v = Ocupados::new();
    for b in caixas {
        // a touceira puxa a folha um pouco para fora do canteiro
        let canto = |x: f32, z: f32| ((x / BLOCO).floor() as i32, (z / BLOCO).floor() as i32);
        let (a, z) = (
            canto(b.min.x - 0.6, b.min.z - 0.6),
            canto(b.max.x + 0.6, b.max.z + 0.6),
        );
        let mut h = 0xcbf2_9ce4_8422_2325;
        for x in b.min.to_array().into_iter().chain(b.max.to_array()) {
            fnv(&mut h, (x * 4.0).round() as i64 as u64);
        }
        for cz in a.1.max(aqui.1 - raio)..=z.1.min(aqui.1 + raio) {
            for cx in a.0.max(aqui.0 - raio)..=z.0.min(aqui.0 + raio) {
                let c = v.entry((cx, cz)).or_default();
                // a ordem da lista muda de quadro em quadro: a soma, não
                c.0 = c.0.wrapping_add(h);
                c.1.push(*b);
            }
        }
    }
    v
}

impl Gramado {
    /// (faltam, prontos) em volta da câmera.
    pub(super) fn pendentes(&self) -> (usize, usize) {
        (self.na_fila.max(self.pedidos.len()), self.canteiros.len())
    }

    fn guardar(&mut self, esperar: bool) {
        for (_, _, (c, origem, m)) in self.oficina.colher(esperar) {
            self.pedidos.remove(&c);
            let folhas = m.map(Arc::new);
            self.canteiros.insert(c, Guardado { folhas, origem });
        }
    }

    /// Põe na cena o gramado em volta da câmera. `esperar` monta tudo agora; `toda` pede todos de uma vez.
    pub(super) fn extrair(
        &mut self,
        q: &QuadroMundo,
        chave: u64,
        chao_de: impl Fn(usize) -> (f32, [f32; 4]),
        camera: Vec3,
        quanto: Vegetacao,
        (esperar, toda): (bool, bool),
        cena: &mut RenderScene,
    ) {
        let (por_m2, cheio, alcance) = quanto.medidas();
        let clima = fator_do_clima(q);
        let def = q.grama_da_cena.clone().unwrap_or_default();
        let rios: Vec<Tracado> = (q.entidades.lista.iter())
            .filter_map(|e| e.def.as_deref())
            .filter_map(Tracado::com_corrente)
            .collect();
        let mut chave = chave;
        rios.iter()
            .for_each(|r| r.marcar(|x| fnv(&mut chave, x.to_bits().into())));
        fnv(&mut chave, quanto as u64);
        fnv(&mut chave, u64::from((clima * 32.0) as u32));
        for x in [
            def.densidade,
            def.altura.unwrap_or(-1.0),
            f32::from(def.especie as u8),
        ]
        .into_iter()
        .chain(def.cor.unwrap_or([-1.0; 3]))
        {
            fnv(&mut chave, x.to_bits().into());
        }
        // o mundo que muda mantém o canteiro de antes na tela até o novo chegar
        if self.de != (q.sessao, quanto) {
            *self = Self {
                de: (q.sessao, quanto),
                ..Self::default()
            };
        }
        let agora = assinatura_dos_obstaculos(cena, q);
        if !self.pedidos.is_empty() {
            self.guardar(false);
            self.pronta = None;
        }
        let onde = (camera * 2.0).floor().as_ivec3().to_array();
        let situacao = (chave, agora, onde);
        if let Some((de, canteiros)) = &self.pronta
            && *de == situacao
        {
            cena.gramado = Some(GramadoCena {
                canteiros: canteiros.clone(),
                cheio,
                alcance,
            });
            return;
        }
        let mapas: Vec<(usize, &Heightfield, f32, [f32; 4])> = (q.terreno.iter().enumerate())
            .filter_map(|(i, c)| match &c.shape {
                Collider::Heightfield(h) if h.nz > 1 => {
                    let (cob, cor) = chao_de(i);
                    Some((i, h, cob * clima, cor))
                }
                _ => None,
            })
            .filter(|m| m.2 > 0.05)
            .collect();
        if mapas.is_empty() || por_m2 <= 0.0 {
            return;
        }
        let raio = (alcance / BLOCO).ceil() as i32;
        let olho = Vec2::new(camera.x, camera.z);
        let aqui = (olho / BLOCO).floor();
        let aqui = (aqui.x as i32, aqui.y as i32);
        // distância da câmera à beira mais perto do canteiro
        let ate = |c: Canto| {
            let a = Vec2::new(c.0 as f32, c.1 as f32) * BLOCO;
            olho.clamp(a, a + Vec2::splat(BLOCO)).distance(olho)
        };
        let mut perto: Vec<(u32, Canto)> = (-raio..=raio)
            .flat_map(|z| (-raio..=raio).map(move |x| (aqui.0 + x, aqui.1 + z)))
            .map(|c| ((ate(c) * 100.0) as u32, c))
            .filter(|(d, _)| *d < (alcance * 100.0) as u32)
            .collect();
        perto.sort_unstable();
        self.canteiros
            .retain(|c, _| (c.0 - aqui.0).abs() <= raio + 2 && (c.1 - aqui.1).abs() <= raio + 2);
        if self.ocupados_de != Some((agora, aqui)) {
            self.ocupados_de = Some((agora, aqui));
            self.ocupados = repartir(&ocupado(cena, q), aqui, raio + 1);
        }
        let teto = if esperar || toda {
            usize::MAX
        } else {
            EM_ANDAMENTO
        };
        let pintadas = pinturas(q);
        self.na_fila = 0;
        for (d, c) in &perto {
            // meio canteiro de folga: a lista maior chega antes de fazer falta
            let perto = (*d as f32 / 100.0 - 2.0).max(0.0);
            let precisa = parte_para(com_as_que_crescem(fracao(perto, cheio, alcance)));
            let em_cima = self.ocupados.get(c);
            let origem = Origem {
                chave,
                obstaculos: em_cima.map_or(0, |o| o.0),
                parte: precisa,
            };
            let serve = self.canteiros.get(c).is_some_and(|g| {
                let o = g.origem;
                (o.chave, o.obstaculos) == (chave, origem.obstaculos)
                    && o.parte >= precisa
                    && (o.parte <= precisa * 7.0 || g.folhas.is_none())
            });
            if serve {
                continue;
            }
            if self.pedidos.contains(c) {
                self.na_fila += 1;
                continue;
            }
            let meio = (Vec2::new(c.0 as f32, c.1 as f32) + Vec2::splat(0.5)) * BLOCO;
            let Some((i, h, cob, chao)) = mapas.iter().find(|m| m.1.covers(meio.x, meio.y)) else {
                let origem = Origem {
                    parte: 1.0,
                    ..origem
                };
                let folhas = None;
                self.canteiros.insert(*c, Guardado { folhas, origem });
                continue;
            };
            if camera.y - h.height_at(meio.x, meio.y) > alcance {
                continue;
            }
            if self.pedidos.len() >= teto {
                self.na_fila += 1;
                continue;
            }
            let (a, b) = (meio - Vec2::splat(BLOCO), meio + Vec2::splat(BLOCO));
            let no_meio = Vec3::new(meio.x, 0.0, meio.y);
            let material = q.terreno[*i].material;
            let por_cima: Vec<_> = (pintadas.iter())
                .filter(|x| x.3.is_none_or(|so| so == material))
                .collect();
            let pintado = (!por_cima.is_empty()).then(|| {
                let ((x0, z0), _) = no_triangulo(h, a + Vec2::splat(BLOCO * 0.5 - 0.6));
                let ((x1, z1), _) = no_triangulo(h, b - Vec2::splat(BLOCO * 0.5 - 0.6));
                let coberturas = (z0..=z1 + 1)
                    .flat_map(|z| (x0..=x1 + 1).map(move |x| (x, z)))
                    .map(|(x, z)| {
                        let no_canto = Vec2::new(x as f32, z as f32) * h.cell;
                        let v = Vec3::new(
                            h.origin.x + no_canto.x,
                            h.sample(x, z),
                            h.origin.z + no_canto.y,
                        );
                        // a última que cobre o canto vale, como no terreno
                        (por_cima.iter().rev())
                            .find(|x| x.0.contains_world(x.1, v))
                            .map_or(1.0, |x| cobertura_de_folhas(q.materiais.name(x.2)))
                    })
                    .collect();
                Pintado {
                    ini: (x0, z0),
                    largura: x1 - x0 + 2,
                    coberturas,
                }
            });
            let pedido = Pedido {
                pintado,
                canto: *c,
                def: def.clone(),
                cobertura: *cob,
                clima,
                chao: *chao,
                por_m2,
                parte: precisa,
                ocupado: em_cima.map(|o| o.1.clone()).unwrap_or_default(),
                rios: (rios.iter())
                    .filter(|r| r.a_margem(no_meio) < 2.0 * BLOCO)
                    .cloned()
                    .collect(),
            };
            let (terreno, i) = (q.terreno.dado.clone(), *i);
            let id = (u64::from(c.0 as u32) << 32) | u64::from(c.1 as u32);
            // um pedido que quebrou não volta com a mesma origem
            let mut sig = chave;
            fnv(&mut sig, origem.obstaculos);
            fnv(&mut sig, precisa.to_bits().into());
            let foi = self.oficina.pedir(id, sig, move || {
                let m = match terreno.get(i).map(|x| &x.shape) {
                    Some(Collider::Heightfield(h)) => montar(&pedido, h),
                    _ => None,
                };
                (pedido.canto, origem, m)
            });
            if foi {
                self.pedidos.insert(*c);
            }
        }
        if esperar {
            self.guardar(true);
            self.na_fila = 0;
        }
        // de perto para longe: a folha da frente poupa a de trás
        let canteiros: Arc<Vec<_>> = Arc::new(
            (perto.iter())
                .filter_map(|(_, c)| self.canteiros.get(c)?.folhas.clone())
                .collect(),
        );
        let quieta = self.na_fila == 0 && self.pedidos.is_empty();
        self.pronta = quieta.then(|| (situacao, canteiros.clone()));
        cena.gramado = Some(GramadoCena {
            canteiros,
            cheio,
            alcance,
        });
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    fn plano() -> Heightfield {
        Heightfield {
            origin: Vec3::new(-40.0, 0.0, -40.0),
            cell: 1.0,
            nx: 81,
            nz: 81,
            heights: vec![0.0; 81 * 81],
        }
    }

    fn pedido(canto: Canto, parte: f32, ocupado: Vec<Aabb>) -> Pedido {
        Pedido {
            canto,
            def: GramaDef::default(),
            cobertura: 1.0,
            clima: 1.0,
            chao: [0.3; 4],
            pintado: None,
            por_m2: 100.0,
            parte,
            ocupado,
            rios: Vec::new(),
        }
    }

    #[test]
    fn a_parte_e_o_comeco_da_lista_inteira() {
        let h = plano();
        let (c, tudo) = (-6..6)
            .find_map(|x| montar(&pedido((x, 0), 1.0, Vec::new()), &h).map(|m| ((x, 0), m)))
            .expect("algum canteiro com grama");
        let parte = montar(&pedido(c, 0.4, Vec::new()), &h).expect("parte");
        assert!(parte.folhas.len() < tudo.folhas.len());
        assert_eq!(parte.folhas[..], tudo.folhas[..parte.folhas.len()]);
        let ordem = |m: &Canteiro| m.folhas.windows(2).all(|p| p[0].chao[3] <= p[1].chao[3]);
        assert!(ordem(&tudo));
    }

    #[test]
    fn a_pintura_tira_a_grama_e_o_pe_fica_no_triangulo() {
        let mut h = plano();
        h.heights[41 * 81 + 41] = 1.0;
        // no meio da célula, a colisão dá a média dos quatro cantos; o desenho, a da diagonal
        let p = Vec2::new(0.5, 0.5);
        assert!((h.height_at(p.x, p.y) - 0.25).abs() < 1e-5);
        assert!(chao_desenhado(&h, &no_triangulo(&h, p)).0.abs() < 1e-5);
        let pintura = |x: f32| {
            Some(Pintado {
                ini: (16, 40),
                largura: 80,
                coberturas: vec![x; 80 * 41],
            })
        };
        let monta = |x: i32, cob: f32| {
            let mut d = pedido((x, 0), 1.0, Vec::new());
            d.pintado = pintura(cob);
            montar(&d, &plano())
        };
        assert!((-5..5).all(|x| monta(x, 0.0).is_none()));
        assert!((-5..5).any(|x| monta(x, 1.0).is_some()));
        assert_eq!(cobertura_de_folhas("terra_batida"), 0.0);
    }

    #[test]
    fn so_o_canteiro_do_obstaculo_muda() {
        let casa = Aabb::new(Vec3::new(9.0, 0.0, 9.0), Vec3::new(11.0, 3.0, 11.0));
        let cerca = Aabb::new(Vec3::new(-30.0, 0.0, 1.0), Vec3::new(-29.0, 1.0, 1.2));
        let (a, b) = (
            repartir(&[casa, cerca], (0, 0), 16),
            repartir(&[cerca, casa], (0, 0), 16),
        );
        assert_eq!(a[&(2, 2)].0, b[&(2, 2)].0, "a ordem não conta");
        let so_cerca = repartir(&[cerca], (0, 0), 16);
        assert!(a.contains_key(&(2, 2)) && !so_cerca.contains_key(&(2, 2)));
        assert_eq!(a[&(-8, 0)], so_cerca[&(-8, 0)]);
        // fora do alcance não entra
        assert!(repartir(&[cerca], (0, 0), 3).is_empty());
    }

    #[test]
    fn nao_nasce_debaixo_de_casa() {
        let tudo = Aabb::new(Vec3::splat(-90.0), Vec3::splat(90.0));
        assert!((-6..6).all(|x| montar(&pedido((x, 0), 1.0, vec![tudo]), &plano()).is_none()));
    }

    #[test]
    fn a_fracao_cai_sem_degrau() {
        let v: Vec<f32> = (0..700)
            .map(|k| fracao(k as f32 * 0.1, 8.0, 60.0))
            .collect();
        assert_eq!((v[0], v[600]), (1.0, 0.0));
        assert!(v.windows(2).all(|p| p[1] <= p[0] && p[0] - p[1] < 0.03));
        assert_eq!(parte_para(0.41), 1.0);
        assert_eq!(parte_para(0.4), 0.4);
        assert_eq!(parte_para(0.0), 0.06);
    }
}
