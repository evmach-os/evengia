//! Humano com a malha base do MakeHuman (CC0).
//!
//! # Arquivo `assets/modelos/humano_base.evhm`
//!
//! Cabeçalho `EVHM` + versão (u32, little-endian) + [`HumanBase`] em postcard comprimido com
//! zstd. Gerado pelo exemplo `converter_makehuman` do crate `import` a partir de
//! `makehuman/data/3dobjs/base.obj` (só o grupo `body`, sem os auxiliares), do esqueleto
//! `default.mhskel` com os pesos `default_weights.mhw` e dos alvos macro de
//! `makehuman/data/targets/macrodetails` (fonte e licença em `assets/modelos/LICENCA-MakeHuman.md`).
//! Posições em metros no referencial do MakeHuman (Y para cima, frente +Z, esquerda +X, origem
//! perto da virilha); pesos já somados nos 17 ossos do humanoide do gerador ([`HUMAN_BONES`]).
//!
//! # Ajuste ao esqueleto ([`fit_human`])
//!
//! 1. **Alvos macro** (como o MakeHuman): gênero, idade (criança, jovem, idoso), músculo e peso
//!    combinam os alvos `universal-*` (gênero × idade × músculo × peso) e os de etnia
//!    (`african|asian|caucasian-*`, etnia × gênero × idade). Gênero e etnia vêm de
//!    `BodyParams::proportions` (`gender`, `african`, `asian`, `caucasian`, como o `.mhm`
//!    importado); idade de `age`; músculo de `muscle_strength` e peso do IMC (`mass / height²`),
//!    pelas inversas das fórmulas do importador `.mhm`.
//! 2. **Ossos** (altura, proporções, idade): cada osso do esqueleto da definição leva o trecho
//!    correspondente da malha: marcos do MakeHuman (quadril, joelho, tornozelo, ombro,
//!    cotovelo, punho, C7, base do crânio, topo) vão para os marcos do esqueleto (âncoras das
//!    articulações). Tronco, pescoço e cabeça só escalam (eixo Y pelo comprimento do trecho,
//!    largura pela altura × `hip_width`/`shoulder_width`); braços e pernas giram em cadeia
//!    (rotação mínima do trecho do MakeHuman para o do esqueleto, com a do pai antes: a pose A
//!    do MakeHuman vira a pose de repouso do gerador) e esticam pelo comprimento; o pé gira só
//!    em torno de Y e escala para a sola ficar em `y = 0`, calcanhar e ponta nos do esqueleto.
//!    Cada vértice é a soma dos trechos pelos pesos (skinning linear).
//! 3. Olhos (esferas no lugar dos auxiliares de olho), cabelo curto pintado no couro cabeludo
//!    e roupa simples opcional (camisa de manga curta, calça, sapato) pelas regiões dos ossos.

use super::{SkinError, SkinFinish, SkinMesh, SkinOptions, SkinSource, SkinWeights, skin_tone_for};
use crate::def::BodyDef;
use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

/// Assinatura do arquivo da malha base.
pub const HUMAN_MAGIC: [u8; 4] = *b"EVHM";
/// Versão do formato da malha base.
pub const HUMAN_FORMAT_VERSION: u32 = 1;
/// Ossos do humanoide do gerador ([`crate::generate`]) usados pelos pesos.
pub const HUMAN_BONES: [&str; 17] = [
    "pelvis",
    "spine_01",
    "spine_02",
    "neck_01",
    "head",
    "upperarm_l",
    "lowerarm_l",
    "hand_l",
    "upperarm_r",
    "lowerarm_r",
    "hand_r",
    "thigh_l",
    "calf_l",
    "foot_l",
    "thigh_r",
    "calf_r",
    "foot_r",
];

/// Alvo (forma) esparso: deslocamento dos vértices listados.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct HumanTarget {
    /// Nome (`universal-female-young-maxmuscle-averageweight`, `caucasian-male-old`...).
    pub name: String,
    /// Vértices deslocados.
    pub indices: Vec<u32>,
    /// Deslocamentos quantizados (× `unit` = metros).
    pub deltas: Vec<[i16; 3]>,
    /// Metros por unidade de `deltas`.
    pub unit: f32,
}

/// Malha base do humano (conteúdo do arquivo `.evhm`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct HumanBase {
    /// Versão do formato.
    pub version: u32,
    /// De onde veio (URL e commit).
    pub source: String,
    /// Licença dos dados.
    pub license: String,
    /// Posições, m (referencial do MakeHuman).
    pub positions: Vec<[f32; 3]>,
    /// Quadriláteros (anti-horário visto de fora).
    pub quads: Vec<[u32; 4]>,
    /// Ossos dos pesos (nomes do humanoide do gerador).
    pub bones: Vec<String>,
    /// Até quatro ossos por vértice (índices em `bones`).
    pub weight_bones: Vec<[u8; 4]>,
    /// Pesos em unorm16 (somam 65535).
    pub weight_values: Vec<[u16; 4]>,
    /// Marcos anatômicos (nome → posição, m).
    pub landmarks: Vec<(String, [f32; 3])>,
    /// Alvos macro.
    pub targets: Vec<HumanTarget>,
    /// Olhos (centro, raio), m.
    pub eyes: Vec<([f32; 3], f32)>,
}

// sem o arquivo a compilação falha: um executável sem a malha montaria outro corpo, com outras partículas
static ARQUIVO_EMBUTIDO: &[u8] = include_bytes!("../../../../assets/modelos/humano_base.evhm");

impl HumanBase {
    /// Codifica no formato do arquivo (cabeçalho + postcard + zstd).
    pub fn encode(&self) -> Result<Vec<u8>, SkinError> {
        let corpo = postcard::to_allocvec(self).map_err(|e| SkinError::Formato(e.to_string()))?;
        let z = zstd::encode_all(&corpo[..], 19).map_err(|e| SkinError::Io {
            caminho: "<memória>".into(),
            erro: e,
        })?;
        let mut out = Vec::with_capacity(z.len() + 8);
        out.extend_from_slice(&HUMAN_MAGIC);
        out.extend_from_slice(&HUMAN_FORMAT_VERSION.to_le_bytes());
        out.extend_from_slice(&z);
        Ok(out)
    }

    /// Lê o formato do arquivo (confere cabeçalho, versão e consistência).
    pub fn decode(bytes: &[u8]) -> Result<Self, SkinError> {
        if bytes.len() < 8 || bytes[..4] != HUMAN_MAGIC {
            return Err(SkinError::Formato("sem o cabeçalho EVHM".into()));
        }
        let v = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
        if v != HUMAN_FORMAT_VERSION {
            return Err(SkinError::Formato(format!(
                "versão {v} (esperada {HUMAN_FORMAT_VERSION})"
            )));
        }
        let corpo = zstd::decode_all(&bytes[8..]).map_err(|e| SkinError::Io {
            caminho: "<memória>".into(),
            erro: e,
        })?;
        let b: HumanBase =
            postcard::from_bytes(&corpo).map_err(|e| SkinError::Formato(e.to_string()))?;
        let n = b.positions.len();
        if n == 0
            || b.weight_bones.len() != n
            || b.weight_values.len() != n
            || b.quads.iter().flatten().any(|&i| i as usize >= n)
            || b.weight_bones
                .iter()
                .flatten()
                .any(|&k| k as usize >= b.bones.len())
            || b.targets.iter().any(|t| {
                t.indices.len() != t.deltas.len() || t.indices.iter().any(|&i| i as usize >= n)
            })
        {
            return Err(SkinError::Formato("índices fora da malha".into()));
        }
        Ok(b)
    }

    /// Lê um arquivo `.evhm`.
    pub fn load(path: &std::path::Path) -> Result<Self, SkinError> {
        let bytes = std::fs::read(path).map_err(|e| SkinError::Io {
            caminho: path.display().to_string(),
            erro: e,
        })?;
        Self::decode(&bytes)
    }

    /// Malha base embutida no binário (`assets/modelos/humano_base.evhm` no momento da
    /// compilação). `None` se o conteúdo é inválido (a pele do humano cai na procedural).
    pub fn embedded() -> Option<&'static HumanBase> {
        static CACHE: OnceLock<Option<HumanBase>> = OnceLock::new();
        CACHE
            .get_or_init(|| match Self::decode(ARQUIVO_EMBUTIDO) {
                Ok(b) => Some(b),
                Err(e) => {
                    eprintln!("bodies: malha base do humano inválida: {e}");
                    None
                }
            })
            .as_ref()
    }

    /// Marco pelo nome.
    pub fn landmark(&self, name: &str) -> Option<Vec3> {
        self.landmarks
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, p)| Vec3::from_array(*p))
    }

    /// Pesos do vértice `i` (índices em `bones`).
    pub fn vertex_weights(&self, i: usize) -> [(usize, f32); 4] {
        let b = self.weight_bones[i];
        let w = self.weight_values[i];
        [0, 1, 2, 3].map(|k| (b[k] as usize, w[k] as f32 / 65535.0))
    }
}

/// Valores dos macros do MakeHuman (0..1) a partir dos parâmetros do corpo.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HumanMacros {
    /// 0 = feminino, 1 = masculino.
    pub gender: f32,
    /// Idade no controle do MakeHuman (0 = 1 ano, 0,1875 = 11, 0,5 = 25, 1 = 90).
    pub age: f32,
    /// Músculo (0,5 = médio).
    pub muscle: f32,
    /// Peso (0,5 = médio).
    pub weight: f32,
    /// Etnias (somam 1): africana, asiática, caucasiana.
    pub ethnic: [f32; 3],
}

impl HumanMacros {
    /// Macros pelas inversas das fórmulas do importador `.mhm`.
    pub fn from_def(def: &BodyDef) -> Self {
        let p = &def.params;
        let prop = |k: &str, d: f32| p.proportions.get(k).copied().unwrap_or(d);
        let gender = prop("gender", 0.5).clamp(0.0, 1.0);
        let anos = p.age.max(0.5);
        let age = if anos < 25.0 {
            if anos <= 11.0 {
                0.1875 * ((anos - 1.0) / 10.0).clamp(0.0, 1.0)
            } else {
                0.1875 + (anos - 11.0) / 14.0 * 0.3125
            }
        } else {
            (0.5 + (anos - 25.0) / 130.0).min(1.0)
        };
        let fator_idade = crate::generate::age_strength(anos).max(0.3);
        let muscle =
            (p.muscle_strength / ((0.85 + 0.3 * gender) * fator_idade) - 0.5).clamp(0.0, 1.0);
        let h = p.height.max(0.3);
        let imc = p.mass / (h * h) / (1.0 + 0.16 * (muscle - 0.5));
        let weight = if imc < 22.0 {
            (imc - 17.0) / 10.0
        } else {
            0.5 + (imc - 22.0) / 24.0
        }
        .clamp(0.0, 1.0);
        let af = prop("african", 1.0 / 3.0).max(0.0);
        let asn = prop("asian", 1.0 / 3.0).max(0.0);
        let ca = prop("caucasian", 1.0 / 3.0).max(0.0);
        let s = (af + asn + ca).max(1e-6);
        Self {
            gender,
            age,
            muscle,
            weight,
            ethnic: [af / s, asn / s, ca / s],
        }
    }

    fn gender_w(&self, g: &str) -> f32 {
        match g {
            "female" => 1.0 - self.gender,
            "male" => self.gender,
            _ => 0.0,
        }
    }

    fn age_w(&self, a: &str) -> f32 {
        let x = self.age;
        let (crianca, jovem, idoso) = if x < 0.1875 {
            (1.0, 0.0, 0.0)
        } else if x < 0.5 {
            let c = (0.5 - x) / 0.3125;
            (c, 1.0 - c, 0.0)
        } else {
            let j = (1.0 - x) / 0.5;
            (0.0, j, 1.0 - j)
        };
        match a {
            "child" => crianca,
            "young" => jovem,
            "old" => idoso,
            _ => 0.0,
        }
    }

    fn tri_w(v: f32, nivel: &str) -> f32 {
        let (min, med, max) = if v < 0.5 {
            (1.0 - 2.0 * v, 2.0 * v, 0.0)
        } else {
            (0.0, 2.0 - 2.0 * v, 2.0 * v - 1.0)
        };
        if nivel.starts_with("min") {
            min
        } else if nivel.starts_with("average") {
            med
        } else if nivel.starts_with("max") {
            max
        } else {
            0.0
        }
    }

    /// Peso de um alvo macro pelo nome.
    pub fn target_weight(&self, name: &str) -> f32 {
        let p: Vec<&str> = name.split('-').collect();
        match p.as_slice() {
            ["universal", g, a, m, w] => {
                self.gender_w(g)
                    * self.age_w(a)
                    * Self::tri_w(self.muscle, m)
                    * Self::tri_w(self.weight, w)
            }
            [etnia, g, a] => {
                let e = match *etnia {
                    "african" => self.ethnic[0],
                    "asian" => self.ethnic[1],
                    "caucasian" => self.ethnic[2],
                    _ => 0.0,
                };
                e * self.gender_w(g) * self.age_w(a)
            }
            _ => 0.0,
        }
    }
}

/// Trecho de um osso: leva pontos do MakeHuman para o espaço do corpo.
#[derive(Clone, Copy, Debug)]
struct Trecho {
    pm: Vec3,
    pe: Vec3,
    rot: Quat,
    eixo: Vec3,
    e1: Vec3,
    e2: Vec3,
    s_pos: f32,
    s_neg: f32,
    rad: [f32; 2],
}

impl Trecho {
    fn aplicar(&self, v: Vec3) -> Vec3 {
        let w = self.rot * (v - self.pm);
        let a = w.dot(self.eixo);
        let b1 = w.dot(self.e1);
        let b2 = w.dot(self.e2);
        let s = if a >= 0.0 { self.s_pos } else { self.s_neg };
        self.pe + self.eixo * (a * s) + self.e1 * (b1 * self.rad[0]) + self.e2 * (b2 * self.rad[1])
    }

    /// Tronco: sem rotação, eixo Y; `sx`, `sz` nas larguras.
    fn tronco(pm: Vec3, pe: Vec3, s_pos: f32, s_neg: f32, sx: f32, sz: f32) -> Self {
        Self {
            pm,
            pe,
            rot: Quat::IDENTITY,
            eixo: Vec3::Y,
            e1: Vec3::X,
            e2: Vec3::Z,
            s_pos,
            s_neg,
            rad: [sx, sz],
        }
    }

    /// Membro: rotação em cadeia (`pai` antes) do trecho `dm` para `de`.
    fn membro(pm: Vec3, pe: Vec3, dm: Vec3, de: Vec3, pai: Quat, s_rad: f32) -> Self {
        let dm_r = (pai * dm).normalize_or(Vec3::NEG_Y);
        let de_n = de.normalize_or(Vec3::NEG_Y);
        let rot = (Quat::from_rotation_arc(dm_r, de_n) * pai).normalize();
        let s = de.length() / dm.length().max(1e-5);
        let e1 = crate::geom::perpendicular(de_n);
        let e2 = de_n.cross(e1);
        Self {
            pm,
            pe,
            rot,
            eixo: de_n,
            e1,
            e2,
            s_pos: s,
            s_neg: s,
            rad: [s_rad, s_rad],
        }
    }
}

fn horizontal(v: Vec3) -> Vec3 {
    Vec3::new(v.x, 0.0, v.z)
}

/// Marcos do esqueleto (espaço do corpo da definição).
struct MarcosCorpo {
    pelve: Vec3,
    lombar: Vec3,
    toracica: Vec3,
    c7: Vec3,
    cranio: Vec3,
    topo: Vec3,
    sola: f32,
    ombro: [Vec3; 2],
    cotovelo: [Vec3; 2],
    punho: [Vec3; 2],
    ponta_mao: [Vec3; 2],
    quadril: [Vec3; 2],
    joelho: [Vec3; 2],
    tornozelo: [Vec3; 2],
    calcanhar: [Vec3; 2],
    ponta_pe: [Vec3; 2],
}

fn marcos_corpo(def: &BodyDef) -> Option<MarcosCorpo> {
    let osso = |n: &str| def.bone(n).map(|b| &def.bones[b]);
    let ancora = |j: &str, b: &str| -> Option<Vec3> {
        def.joints
            .iter()
            .find(|x| x.name == j)
            .map(|x| x.anchor)
            .or_else(|| osso(b).map(|o| o.head))
    };
    let externo = |n: &str| -> f32 {
        osso(n).map_or(0.0, |o| {
            o.radius + def.flesh.as_ref().map_or(0.0, |f| f.thickness_of(n))
        })
    };
    let ponta = |n: &str| -> Option<Vec3> {
        let o = osso(n)?;
        let u = (o.tail - o.head).normalize_or(Vec3::NEG_Y);
        Some(o.tail + u * externo(n))
    };
    let cabeca = osso("head")?;
    let u_cab = (cabeca.tail - cabeca.head).normalize_or(Vec3::Y);
    let sola = def
        .bones
        .iter()
        .map(|b| {
            let r = b.radius + def.flesh.as_ref().map_or(0.0, |f| f.thickness_of(&b.name));
            b.head.y.min(b.tail.y) - r
        })
        .fold(f32::INFINITY, f32::min);
    let mut m = MarcosCorpo {
        pelve: osso("pelvis")?.head,
        lombar: ancora("lumbar", "spine_01")?,
        toracica: ancora("thoracic", "spine_02")?,
        c7: ancora("neck", "neck_01")?,
        cranio: ancora("head", "head")?,
        topo: cabeca.tail + u_cab * externo("head"),
        sola: if sola.is_finite() { sola } else { 0.0 },
        ombro: [Vec3::ZERO; 2],
        cotovelo: [Vec3::ZERO; 2],
        punho: [Vec3::ZERO; 2],
        ponta_mao: [Vec3::ZERO; 2],
        quadril: [Vec3::ZERO; 2],
        joelho: [Vec3::ZERO; 2],
        tornozelo: [Vec3::ZERO; 2],
        calcanhar: [Vec3::ZERO; 2],
        ponta_pe: [Vec3::ZERO; 2],
    };
    for (i, s) in ["l", "r"].into_iter().enumerate() {
        m.ombro[i] = ancora(&format!("shoulder_{s}"), &format!("upperarm_{s}"))?;
        m.cotovelo[i] = ancora(&format!("elbow_{s}"), &format!("lowerarm_{s}"))?;
        m.punho[i] = ancora(&format!("wrist_{s}"), &format!("hand_{s}"))?;
        m.ponta_mao[i] = ponta(&format!("hand_{s}"))?;
        m.quadril[i] = ancora(&format!("hip_{s}"), &format!("thigh_{s}"))?;
        m.joelho[i] = ancora(&format!("knee_{s}"), &format!("calf_{s}"))?;
        m.tornozelo[i] = ancora(&format!("ankle_{s}"), &format!("foot_{s}"))?;
        let pe = osso(&format!("foot_{s}"))?;
        let u = (pe.tail - pe.head).normalize_or(Vec3::Z);
        let r = externo(&format!("foot_{s}"));
        m.calcanhar[i] = pe.head - u * r;
        m.ponta_pe[i] = pe.tail + u * r;
    }
    Some(m)
}

/// Esfera de latitude/longitude (olho) com a frente em +Z.
fn esfera(
    centro: Vec3,
    raio: f32,
    aneis: u32,
    setores: u32,
) -> (Vec<Vec3>, Vec<Vec3>, Vec<[u32; 3]>) {
    let mut p = Vec::new();
    let mut n = Vec::new();
    let mut t = Vec::new();
    // polos em ±Z
    p.push(centro + Vec3::Z * raio);
    n.push(Vec3::Z);
    for a in 1..aneis {
        let th = std::f32::consts::PI * a as f32 / aneis as f32;
        for s in 0..setores {
            let ph = std::f32::consts::TAU * s as f32 / setores as f32;
            let d = Vec3::new(th.sin() * ph.cos(), th.sin() * ph.sin(), th.cos());
            p.push(centro + d * raio);
            n.push(d);
        }
    }
    p.push(centro - Vec3::Z * raio);
    n.push(-Vec3::Z);
    let ult = (p.len() - 1) as u32;
    let anel = |a: u32, s: u32| 1 + (a - 1) * setores + (s % setores);
    for s in 0..setores {
        t.push([0, anel(1, s), anel(1, s + 1)]);
    }
    for a in 1..aneis - 1 {
        for s in 0..setores {
            let (i0, i1) = (anel(a, s), anel(a, s + 1));
            let (j0, j1) = (anel(a + 1, s), anel(a + 1, s + 1));
            t.push([i0, j0, j1]);
            t.push([i0, j1, i1]);
        }
    }
    for s in 0..setores {
        t.push([ult, anel(aneis - 1, s + 1), anel(aneis - 1, s)]);
    }
    (p, n, t)
}

/// Ajusta a malha base ao esqueleto da definição. `None` se faltar algum osso do humanoide
/// do gerador ou marco no arquivo.
pub fn fit_human(base: &HumanBase, def: &BodyDef, opts: &SkinOptions) -> Option<SkinMesh> {
    // osso do arquivo → osso da definição
    let mapa: Vec<u16> = base
        .bones
        .iter()
        .map(|n| def.bone(n).map(|b| b as u16))
        .collect::<Option<_>>()?;
    // marcos na malha neutra (regiões de roupa e cabelo)
    let lm0 = |n: &str| base.landmark(n);
    let lados = ["l", "r"];
    let e = marcos_corpo(def)?;

    // ---- alvos macro ----
    let macros = HumanMacros::from_def(def);
    let mut pos: Vec<Vec3> = base
        .positions
        .iter()
        .map(|p| Vec3::from_array(*p))
        .collect();
    for t in &base.targets {
        let w = macros.target_weight(&t.name);
        if w.abs() < 1e-4 {
            continue;
        }
        let k = w * t.unit;
        for (&i, d) in t.indices.iter().zip(&t.deltas) {
            pos[i as usize] += Vec3::new(d[0] as f32, d[1] as f32, d[2] as f32) * k;
        }
    }

    // ---- marcos do MakeHuman (acompanham os alvos: média ponderada do deslocamento dos
    // vértices mais próximos; topo e sola pelos extremos da malha deformada) ----
    let deslocamento = |q: Vec3| -> Vec3 {
        let mut viz: Vec<(f32, usize)> = base
            .positions
            .iter()
            .enumerate()
            .map(|(i, p)| ((Vec3::from_array(*p) - q).length_squared(), i))
            .collect();
        let k = 12.min(viz.len());
        if k == 0 {
            return Vec3::ZERO;
        }
        viz.select_nth_unstable_by(k - 1, |a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let mut soma = Vec3::ZERO;
        let mut pesos = 0.0;
        for &(d2, i) in &viz[..k] {
            let w = 1.0 / (d2.sqrt() + 1e-3);
            soma += (pos[i] - Vec3::from_array(base.positions[i])) * w;
            pesos += w;
        }
        soma / pesos.max(1e-9)
    };
    let lm = |n: &str| -> Option<Vec3> {
        let q = base.landmark(n)?;
        Some(q + deslocamento(q))
    };
    let (mut y_min, mut y_max) = (f32::INFINITY, f32::NEG_INFINITY);
    for p in &pos {
        y_min = y_min.min(p.y);
        y_max = y_max.max(p.y);
    }
    let m_pelve = lm("pelve")?;
    let m_c7 = lm("c7")?;
    let m_cranio = lm("cranio")?;
    let m_topo = Vec3::new(0.0, y_max, lm0("topo")?.z);
    let m_sola = Vec3::new(0.0, y_min, 0.0);
    let eixo_y = |y: f32| Vec3::new(0.0, y, 0.0);
    let frac = |a: Vec3| (a.y - e.pelve.y) / (e.c7.y - e.pelve.y).max(1e-4);
    let m_pel = eixo_y(m_pelve.y);
    let m_lom = eixo_y(m_pelve.y + frac(e.lombar) * (m_c7.y - m_pelve.y));
    let m_tor = eixo_y(m_pelve.y + frac(e.toracica) * (m_c7.y - m_pelve.y));
    let m_c7v = eixo_y(m_c7.y);
    let m_cra = eixo_y(m_cranio.y);
    let altura_m = (m_topo.y - m_sola.y).max(0.1);
    let altura_e = (e.topo.y - e.sola).max(0.05);
    let s_h = altura_e / altura_m;
    let prop = |k: &str| def.params.proportions.get(k).copied().unwrap_or(1.0);
    let m_ombro_x = lm("ombro_l")?.x.abs().max(0.01);
    let sh_r = (e.ombro[0].x.abs() / (m_ombro_x * s_h)).clamp(0.75, 1.4);
    let hip_r = prop("hip_width").clamp(0.7, 1.4);

    // ---- trechos (ordem de `HUMAN_BONES`) ----
    let ratio = |a: f32, b: f32| a / b.max(1e-4);
    let s_pel = ratio(e.lombar.y - e.pelve.y, m_lom.y - m_pel.y);
    let s_lom = ratio(e.toracica.y - e.lombar.y, m_tor.y - m_lom.y);
    let s_tor = ratio(e.c7.y - e.toracica.y, m_c7v.y - m_tor.y);
    let s_pes = ratio(e.cranio.y - e.c7.y, m_cra.y - m_c7v.y);
    // a cabeça segue a escala do corpo: o "topo" do esqueleto é a ponta do osso mais o raio
    // dele e a carne, folga que, usada sozinha, inflava a cabeça nas três direções (cabeça
    // desproporcional, bem maior que o corpo pedia). Só uma pequena margem em volta de `s_h`.
    let s_cab = ratio(e.topo.y - e.cranio.y, m_topo.y - m_cra.y).clamp(s_h * 0.92, s_h * 1.05);
    let t_pelvis = Trecho::tronco(m_pel, eixo_y(e.pelve.y), s_pel, s_h, s_h * hip_r, s_h);
    let t_lombar = Trecho::tronco(
        m_lom,
        eixo_y(e.lombar.y),
        s_lom,
        s_pel,
        s_h * 0.5 * (hip_r + sh_r),
        s_h,
    );
    let t_torax = Trecho::tronco(m_tor, eixo_y(e.toracica.y), s_tor, s_lom, s_h * sh_r, s_h);
    let t_pescoco = Trecho::tronco(m_c7v, eixo_y(e.c7.y), s_pes, s_tor, s_h, s_h);
    let t_cabeca = Trecho::tronco(m_cra, e.cranio, s_cab, s_cab, s_cab, s_cab);
    let mut trechos: Vec<Trecho> = vec![t_pelvis, t_lombar, t_torax, t_pescoco, t_cabeca];
    let mut bracos = Vec::new();
    for (i, s) in lados.into_iter().enumerate() {
        let (mo, mc, mp, mt) = (
            lm(&format!("ombro_{s}"))?,
            lm(&format!("cotovelo_{s}"))?,
            lm(&format!("punho_{s}"))?,
            lm(&format!("ponta_mao_{s}"))?,
        );
        let pe = t_torax.aplicar(mo);
        let sup = Trecho::membro(mo, pe, mc - mo, e.cotovelo[i] - pe, Quat::IDENTITY, s_h);
        let pe = sup.aplicar(mc);
        let inf = Trecho::membro(mc, pe, mp - mc, e.punho[i] - pe, sup.rot, s_h);
        let pe = inf.aplicar(mp);
        let mao = Trecho::membro(mp, pe, mt - mp, e.ponta_mao[i] - pe, inf.rot, s_h);
        bracos.push([sup, inf, mao]);
    }
    for b in &bracos {
        trechos.extend_from_slice(b);
    }
    let mut pernas = Vec::new();
    for (i, s) in lados.into_iter().enumerate() {
        let (mq, mj, mt, mc, mp) = (
            lm(&format!("quadril_{s}"))?,
            lm(&format!("joelho_{s}"))?,
            lm(&format!("tornozelo_{s}"))?,
            lm(&format!("calcanhar_{s}"))?,
            lm(&format!("ponta_pe_{s}"))?,
        );
        let pe = t_pelvis.aplicar(mq);
        let coxa = Trecho::membro(mq, pe, mj - mq, e.joelho[i] - pe, Quat::IDENTITY, s_h);
        let pe = coxa.aplicar(mj);
        let canela = Trecho::membro(mj, pe, mt - mj, e.tornozelo[i] - pe, coxa.rot, s_h);
        let pe = canela.aplicar(mt);
        // pé: só gira em Y; frente e trás escalam até a ponta e o calcanhar do esqueleto, a
        // altura leva a sola a y = sola do esqueleto
        let hm = horizontal(mp - mc).normalize_or(Vec3::Z);
        let he = horizontal(e.ponta_pe[i] - e.calcanhar[i]).normalize_or(Vec3::Z);
        let rot = Quat::from_rotation_arc(hm, he);
        let frente_m = (mp - mt).dot(hm).max(0.01);
        let tras_m = (mt - mc).dot(hm).max(0.01);
        let frente_e = (e.ponta_pe[i] - pe).dot(he).max(0.01);
        let tras_e = (pe - e.calcanhar[i]).dot(he).max(0.01);
        let s_y = ratio(pe.y - e.sola, mt.y - m_sola.y);
        let lat = he.cross(Vec3::Y).normalize_or(Vec3::X);
        let pe_t = Trecho {
            pm: mt,
            pe,
            rot,
            eixo: he,
            e1: Vec3::Y,
            e2: lat,
            s_pos: frente_e / frente_m,
            s_neg: tras_e / tras_m,
            rad: [s_y, s_h],
        };
        pernas.push([coxa, canela, pe_t]);
    }
    for p in &pernas {
        trechos.extend_from_slice(p);
    }
    // trechos na ordem dos ossos do arquivo
    let por_nome: Vec<Trecho> = base
        .bones
        .iter()
        .map(|n| HUMAN_BONES.iter().position(|h| h == n).map(|k| trechos[k]))
        .collect::<Option<_>>()?;

    // ---- skinning da pose do MakeHuman para a do esqueleto ----
    let n = pos.len();
    let mut out = SkinMesh {
        source: SkinSource::MakeHuman,
        ..SkinMesh::default()
    };
    out.positions.reserve(n + 400);
    out.weights.reserve(n + 400);
    for (i, &p) in pos.iter().enumerate() {
        let mut acc = Vec3::ZERO;
        let mut soma = 0.0;
        let mut pares: Vec<(u16, f32)> = Vec::with_capacity(4);
        for (b, w) in base.vertex_weights(i) {
            if w <= 0.0 {
                continue;
            }
            acc += por_nome[b].aplicar(p) * w;
            soma += w;
            pares.push((mapa[b], w));
        }
        out.positions
            .push(if soma > 0.0 { acc / soma } else { p * s_h });
        out.weights.push(SkinWeights::from_pairs(&mut pares));
    }
    for q in &base.quads {
        // divide pela diagonal mais curta
        let d02 = pos[q[0] as usize].distance_squared(pos[q[2] as usize]);
        let d13 = pos[q[1] as usize].distance_squared(pos[q[3] as usize]);
        if d02 <= d13 {
            out.triangles.push([q[0], q[1], q[2]]);
            out.triangles.push([q[0], q[2], q[3]]);
        } else {
            out.triangles.push([q[0], q[1], q[3]]);
            out.triangles.push([q[1], q[2], q[3]]);
        }
    }

    // ---- regiões: pele, cabelo, roupa ----
    let tom = opts.skin_tone.unwrap_or_else(|| skin_tone_for(def));
    let olho = lm0("olho_l").unwrap_or(Vec3::new(0.031, 0.728, 0.125));
    let idx = |nome: &str| {
        base.bones
            .iter()
            .position(|b| b == nome)
            .unwrap_or(usize::MAX)
    };
    let (b_cab, b_pes) = (idx("head"), idx("neck_01"));
    let tronco = [idx("spine_01"), idx("spine_02")];
    let pelve = idx("pelvis");
    let bracos_sup = [idx("upperarm_l"), idx("upperarm_r")];
    let coxas = [idx("thigh_l"), idx("thigh_r"), idx("calf_l"), idx("calf_r")];
    let pes = [idx("foot_l"), idx("foot_r")];
    let ombros = [lm0("ombro_l")?, lm0("ombro_r")?];
    let cotovelos = [lm0("cotovelo_l")?, lm0("cotovelo_r")?];
    let tornozelo_y = lm0("tornozelo_l")?.y;
    let m_c7_neutro = lm0("c7")?.y;
    for (i, &p0) in base.positions.iter().enumerate() {
        let p = Vec3::from_array(p0);
        let ws = base.vertex_weights(i);
        let peso = |b: usize| -> f32 { ws.iter().filter(|x| x.0 == b).map(|x| x.1).sum() };
        let mut dom = ws[0];
        for x in ws {
            if x.1 > dom.1 {
                dom = x;
            }
        }
        let cabelo = peso(b_cab) > 0.5 && {
            let ez = olho.z + 0.012;
            p.y > olho.y + 0.058
                || (p.z < ez - 0.05 && p.y > olho.y + 0.022 && p.x.abs() < 0.07)
                || (p.z < ez - 0.095 && p.y > olho.y - 0.05 && p.x.abs() < 0.062)
        };
        let (fin, cor) = if cabelo {
            (SkinFinish::Cabelo, opts.hair)
        } else if !opts.clothing || dom.0 == b_cab || dom.0 == b_pes && p.y > m_c7_neutro - 0.03 {
            (SkinFinish::Pele, tom)
        } else if pes.contains(&dom.0) || (coxas.contains(&dom.0) && p.y < tornozelo_y + 0.02) {
            (SkinFinish::Calcado, opts.shoes)
        } else if dom.0 == pelve || coxas.contains(&dom.0) {
            (SkinFinish::Roupa, opts.pants)
        } else if tronco.contains(&dom.0) || dom.0 == b_pes {
            (SkinFinish::Roupa, opts.shirt)
        } else if let Some(k) = bracos_sup.iter().position(|&b| b == dom.0) {
            let (o, c) = (ombros[k], cotovelos[k]);
            let t = (p - o).dot(c - o) / (c - o).length_squared().max(1e-6);
            if t < 0.5 {
                (SkinFinish::Roupa, opts.shirt)
            } else {
                (SkinFinish::Pele, tom)
            }
        } else {
            (SkinFinish::Pele, tom)
        };
        out.finishes.push(fin);
        out.colors.push(cor);
    }

    // ---- olhos ----
    let cab_def = def.bone("head")? as u16;
    for (c, r) in &base.eyes {
        let c0 = Vec3::from_array(*c);
        let c = t_cabeca.aplicar(c0 + deslocamento(c0) - Vec3::Z * (r * 0.12));
        let (p, nrm, t) = esfera(c, r * s_cab * 0.9, 10, 16);
        let base_i = out.positions.len() as u32;
        for (q, d) in p.iter().zip(&nrm) {
            out.positions.push(*q);
            out.weights.push(SkinWeights {
                bones: [cab_def, 0, 0, 0],
                weights: [1.0, 0.0, 0.0, 0.0],
            });
            out.finishes.push(SkinFinish::Olho);
            out.colors.push(if d.z > 0.95 {
                [0.01, 0.01, 0.01]
            } else if d.z > 0.84 {
                [0.12, 0.07, 0.035]
            } else {
                [0.75, 0.73, 0.7]
            });
        }
        out.triangles.extend(
            t.iter()
                .map(|x| [x[0] + base_i, x[1] + base_i, x[2] + base_i]),
        );
    }
    out.recompute_normals();
    Some(out)
}
