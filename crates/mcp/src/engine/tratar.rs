//! Acerto do que foi gerado ou importado antes de entrar no projeto: modelo 3D aprumado, sem pedaços
//! soltos e com a origem na base; som num volume percebido igual para música, efeito e voz.

use audio::SampleBuffer;
use glam::{Quat, Vec3};
use serde_json::{Value, json};

/// Volume percebido dos sons do projeto, LUFS (ITU-R BS.1770).
const LUFS_ALVO: f64 = -18.0;
/// Pico máximo depois do acerto (-1 dBFS).
const PICO_MAX: f32 = 0.891;
/// Maior reforço, dB: acima disso só se levantaria ruído.
const GANHO_MAX_DB: f64 = 30.0;

/// Fator de segundo grau, na forma direta.
struct Filtro([f64; 5]);

impl Filtro {
    fn passar(&self, x: &mut [f64]) {
        let [b0, b1, b2, a1, a2] = self.0;
        let (mut x1, mut x2, mut y1, mut y2) = (0.0, 0.0, 0.0, 0.0);
        for v in x {
            let y = b0 * *v + b1 * x1 + b2 * x2 - a1 * y1 - a2 * y2;
            (x2, x1, y2, y1) = (x1, *v, y1, y);
            *v = y;
        }
    }
}

/// Os dois filtros da ponderação K, para qualquer taxa.
fn ponderacao_k(taxa: f64) -> [Filtro; 2] {
    let k = (std::f64::consts::PI * 1_681.974_450_955_533 / taxa).tan();
    let (q, vh) = (
        0.707_175_236_955_419_6_f64,
        10f64.powf(3.999_843_853_973_347 / 20.0),
    );
    let vb = vh.powf(0.499_666_774_154_541_6);
    let a0 = 1.0 + k / q + k * k;
    let agudos = Filtro([
        (vh + vb * k / q + k * k) / a0,
        2.0 * (k * k - vh) / a0,
        (vh - vb * k / q + k * k) / a0,
        2.0 * (k * k - 1.0) / a0,
        (1.0 - k / q + k * k) / a0,
    ]);
    let k = (std::f64::consts::PI * 38.135_470_876_024_44 / taxa).tan();
    let q = 0.500_327_037_323_877_3;
    let a0 = 1.0 + k / q + k * k;
    let graves = Filtro([
        1.0,
        -2.0,
        1.0,
        2.0 * (k * k - 1.0) / a0,
        (1.0 - k / q + k * k) / a0,
    ]);
    [agudos, graves]
}

/// Volume percebido, LUFS. `None` em silêncio.
fn lufs(b: &SampleBuffer) -> Option<f64> {
    let canais = usize::from(b.canais());
    let filtros = ponderacao_k(f64::from(b.taxa()));
    let mut energia = vec![0.0f64; b.quadros()];
    for c in 0..canais {
        let mut x: Vec<f64> = b.dados()[c..]
            .iter()
            .step_by(canais)
            .map(|v| f64::from(*v))
            .collect();
        filtros.iter().for_each(|f| f.passar(&mut x));
        for (e, v) in energia.iter_mut().zip(&x) {
            // Mono sai nas duas caixas.
            *e += v * v * if canais == 1 { 2.0 } else { 1.0 };
        }
    }
    if energia.is_empty() {
        return None;
    }
    let janela = (b.taxa() as usize * 2 / 5).clamp(1, energia.len());
    let blocos: Vec<f64> = (0..=energia.len() - janela)
        .step_by((janela / 4).max(1))
        .map(|i| energia[i..i + janela].iter().sum::<f64>() / janela as f64)
        .collect();
    let media = |piso: f64| {
        let v: Vec<f64> = blocos.iter().copied().filter(|e| *e > piso).collect();
        (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64)
    };
    let em_energia = |l: f64| 10f64.powf((l + 0.691) / 10.0);
    let absoluto = em_energia(-70.0);
    let relativo = media(absoluto)? * 0.1;
    Some(-0.691 + 10.0 * media(absoluto.max(relativo))?.log10())
}

/// Segura os picos sem distorcer: o ganho desce antes do pico e volta depois.
fn limitar(dados: &mut [f32], canais: usize, taxa: u32) {
    let n = dados.len() / canais;
    let raio = (taxa as usize / 200).max(1);
    let preciso: Vec<f32> = dados
        .chunks_exact(canais)
        .map(|q| {
            let p = q.iter().fold(0.0f32, |a, v| a.max(v.abs()));
            if p > PICO_MAX { PICO_MAX / p } else { 1.0 }
        })
        .collect();
    if n <= 2 * raio {
        let g = preciso.iter().copied().fold(1.0, f32::min);
        dados.iter_mut().for_each(|v| *v *= g);
        return;
    }
    // Em volta: num laço, o ganho do fim emenda no do começo.
    let em = |i: usize| i % n;
    let mut minimo = vec![1.0f32; n];
    for (i, g) in preciso.iter().enumerate().filter(|(_, g)| **g < 1.0) {
        for j in 0..=2 * raio {
            let k = em(i + n + j - raio);
            minimo[k] = minimo[k].min(*g);
        }
    }
    let largura = (2 * raio + 1) as f64;
    let mut soma: f64 = (0..=2 * raio)
        .map(|j| f64::from(minimo[em(n + j - raio)]))
        .sum();
    for (i, q) in dados.chunks_exact_mut(canais).enumerate() {
        let g = (soma / largura) as f32;
        q.iter_mut().for_each(|v| *v *= g);
        soma += f64::from(minimo[em(i + raio + 1)]) - f64::from(minimo[em(i + n - raio)]);
    }
}

/// O WAV no volume padrão, com o volume de antes e o de depois. `None` se já está nele ou é silêncio.
pub(super) fn volume_padrao(wav: &[u8]) -> Result<Option<(Vec<u8>, f64, f64)>, String> {
    let b = SampleBuffer::decodificar(wav, "som").map_err(|e| e.to_string())?;
    let Some(antes) = lufs(&b) else {
        return Ok(None);
    };
    let ganho_db = (LUFS_ALVO - antes).min(GANHO_MAX_DB);
    if ganho_db.abs() < 0.5 {
        return Ok(None);
    }
    let ganho = 10f64.powf(ganho_db / 20.0) as f32;
    let mut dados: Vec<f32> = b.dados().iter().map(|v| v * ganho).collect();
    limitar(&mut dados, usize::from(b.canais()), b.taxa());
    let novo = SampleBuffer::novo(b.taxa(), b.canais(), dados).map_err(|e| e.to_string())?;
    let depois = lufs(&novo).unwrap_or(antes);
    Ok(Some((em_wav(&novo), antes, depois)))
}

/// WAV PCM de 16 bits.
fn em_wav(b: &SampleBuffer) -> Vec<u8> {
    let (canais, taxa) = (b.canais(), b.taxa());
    let bytes = (b.dados().len() * 2) as u32;
    let mut v = Vec::with_capacity(44 + bytes as usize);
    v.extend(b"RIFF");
    v.extend((36 + bytes).to_le_bytes());
    v.extend(b"WAVEfmt ");
    v.extend(16u32.to_le_bytes());
    v.extend(1u16.to_le_bytes());
    v.extend(canais.to_le_bytes());
    v.extend(taxa.to_le_bytes());
    v.extend((taxa * u32::from(canais) * 2).to_le_bytes());
    v.extend((canais * 2).to_le_bytes());
    v.extend(16u16.to_le_bytes());
    v.extend(b"data");
    v.extend(bytes.to_le_bytes());
    for s in b.dados() {
        v.extend(((s.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes());
    }
    v
}

/// Pedaço com menos faces que esta fração do maior é sobra da geração.
const SOLTO: f32 = 0.02;
/// Maior inclinação corrigida, graus.
const INCLINACAO_MAX: f32 = 25.0;
/// Faces até este ângulo da base são dela, graus: a base de um gerador é rugosa.
const RUGOSIDADE: f32 = 25.0;

/// O que mudou num modelo.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Aprumado {
    pub soltos: usize,
    pub graus: f32,
}

/// Uma malha de gerador: posições e índices no bloco binário do GLB.
struct Glb {
    json: Value,
    bin: Vec<u8>,
}

fn u32_em(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?))
}

impl Glb {
    fn ler(b: &[u8]) -> Option<Self> {
        if b.get(..4)? != b"glTF" {
            return None;
        }
        let n = u32_em(b, 12)? as usize;
        let json = serde_json::from_slice(b.get(20..20 + n)?).ok()?;
        let m = u32_em(b, 20 + n)? as usize;
        let bin = b.get(28 + n..28 + n + m)?.to_vec();
        Some(Self { json, bin })
    }

    fn gravar(&self) -> Vec<u8> {
        let mut j = self.json.to_string().into_bytes();
        j.resize(j.len().next_multiple_of(4), b' ');
        let mut bin = self.bin.clone();
        bin.resize(bin.len().next_multiple_of(4), 0);
        let mut v = b"glTF".to_vec();
        v.extend(2u32.to_le_bytes());
        v.extend(((28 + j.len() + bin.len()) as u32).to_le_bytes());
        v.extend((j.len() as u32).to_le_bytes());
        v.extend(b"JSON");
        v.extend(j);
        v.extend((bin.len() as u32).to_le_bytes());
        v.extend(b"BIN\0");
        v.extend(bin);
        v
    }

    /// (tipo do componente, quantidade, começo, passo) de um acessor.
    fn acessor(&self, i: &Value, tamanho: usize) -> Option<(u64, usize, usize, usize)> {
        let a = &self.json["accessors"][i.as_u64()? as usize];
        let v = &self.json["bufferViews"][a["bufferView"].as_u64()? as usize];
        let zero = |x: &Value| x.as_u64().unwrap_or(0) as usize;
        let passo = v["byteStride"].as_u64().map_or(tamanho, |p| p as usize);
        let (n, inicio) = (
            a["count"].as_u64()? as usize,
            zero(&v["byteOffset"]) + zero(&a["byteOffset"]),
        );
        let cabe = n == 0 || inicio + (n - 1) * passo + tamanho <= self.bin.len();
        (cabe && a.get("sparse").is_none()).then_some((
            a["componentType"].as_u64()?,
            n,
            inicio,
            passo,
        ))
    }

    fn vetores(&self, i: &Value) -> Option<Vec<Vec3>> {
        let (tipo, n, inicio, passo) = self.acessor(i, 12)?;
        (tipo == 5126).then_some(())?;
        (0..n)
            .map(|k| {
                let f = |e: usize| Some(f32::from_bits(u32_em(&self.bin, inicio + k * passo + e)?));
                Some(Vec3::new(f(0)?, f(4)?, f(8)?))
            })
            .collect()
    }

    fn por_vetores(&mut self, i: &Value, v: &[Vec3]) -> Option<()> {
        let (_, _, inicio, passo) = self.acessor(i, 12)?;
        for (k, p) in v.iter().enumerate() {
            for (e, x) in p.to_array().into_iter().enumerate() {
                let o = inicio + k * passo + e * 4;
                self.bin[o..o + 4].copy_from_slice(&x.to_le_bytes());
            }
        }
        Some(())
    }
}

/// Pedaço de cada triângulo, juntando vértices no mesmo lugar (as costuras da textura os repetem).
fn pedacos(pos: &[Vec3], tri: &[[usize; 3]]) -> Vec<usize> {
    fn raiz(pai: &mut [usize], mut i: usize) -> usize {
        while pai[i] != i {
            pai[i] = pai[pai[i]];
            i = pai[i];
        }
        i
    }
    let mut pai: Vec<usize> = (0..pos.len()).collect();
    let mut lugar = std::collections::BTreeMap::new();
    for (i, p) in pos.iter().enumerate() {
        let j = *lugar.entry(p.to_array().map(f32::to_bits)).or_insert(i);
        pai[i] = j;
    }
    for t in tri {
        let a = raiz(&mut pai, t[0]);
        for v in &t[1..] {
            let b = raiz(&mut pai, *v);
            pai[b] = a;
        }
    }
    tri.iter().map(|t| raiz(&mut pai, t[0])).collect()
}

/// Rotação que deita a base plana no chão. Sem base plana clara (um boneco, uma bola), nenhuma.
fn aprumar(pos: &[Vec3], tri: &[[usize; 3]]) -> Quat {
    let usados = || tri.iter().flatten().map(|i| pos[*i]);
    let min = usados().fold(Vec3::INFINITY, Vec3::min);
    let max = usados().fold(Vec3::NEG_INFINITY, Vec3::max);
    let planta = (max.x - min.x) * (max.z - min.z);
    // Faces de baixo, viradas para baixo, com a área no comprimento.
    let faces: Vec<Vec3> = tri
        .iter()
        .filter(|t| {
            let y = (pos[t[0]].y + pos[t[1]].y + pos[t[2]].y) / 3.0;
            y < min.y + 0.35 * (max.y - min.y)
        })
        .map(|t| 0.5 * (pos[t[1]] - pos[t[0]]).cross(pos[t[2]] - pos[t[0]]))
        .filter(|n| n.length_squared() > 0.0)
        .collect();
    let mut eixo = Vec3::NEG_Y;
    let mut area = 0.0;
    for _ in 0..12 {
        let soma: Vec3 = faces
            .iter()
            .filter(|n| n.angle_between(eixo) < RUGOSIDADE.to_radians())
            .sum();
        area = soma.length();
        let Some(e) = soma.try_normalize() else {
            return Quat::IDENTITY;
        };
        eixo = e;
    }
    let graus = eixo.angle_between(Vec3::NEG_Y).to_degrees();
    if area < 0.25 * planta || !(1.0..=INCLINACAO_MAX).contains(&graus) {
        return Quat::IDENTITY;
    }
    Quat::from_rotation_arc(eixo, Vec3::NEG_Y)
}

/// Modelo de gerador (uma malha parada, sem esqueleto) aprumado, sem pedaços soltos e com a origem no
/// meio da base. `None`: não é desse tipo, e fica como veio.
pub(super) fn aprumar_glb(dados: &[u8]) -> Option<(Vec<u8>, Aprumado)> {
    let mut g = Glb::ler(dados)?;
    let um = |v: &Value| v.as_array().map_or(0, Vec::len) == 1;
    let parado = ["skins", "animations"]
        .iter()
        .all(|c| g.json.get(*c).is_none());
    let no = &g.json["nodes"][0];
    let sem_mudanca = ["matrix", "translation", "rotation", "scale"]
        .iter()
        .all(|c| no.get(*c).is_none());
    let prims = g.json["meshes"][0]["primitives"].clone();
    if !(parado && sem_mudanca && um(&g.json["nodes"]) && um(&g.json["meshes"]) && um(&prims)) {
        return None;
    }
    let p = &prims[0];
    if p.get("targets").is_some() || p["mode"].as_u64().unwrap_or(4) != 4 {
        return None;
    }
    let atributos = &p["attributes"];
    let mut pos = g.vetores(&atributos["POSITION"])?;
    let lado =
        match g.json["accessors"][p["indices"].as_u64()? as usize]["componentType"].as_u64()? {
            5125 => 4,
            5123 => 2,
            _ => return None,
        };
    let (_, n, inicio, passo) = g.acessor(&p["indices"], lado)?;
    let indice = |k: usize| {
        let o = inicio + k * passo;
        if lado == 4 {
            u32_em(&g.bin, o).map(|i| i as usize)
        } else {
            Some(usize::from(u16::from_le_bytes(
                g.bin.get(o..o + 2)?.try_into().ok()?,
            )))
        }
    };
    let tri: Vec<[usize; 3]> = (0..n / 3)
        .map(|t| Some([indice(3 * t)?, indice(3 * t + 1)?, indice(3 * t + 2)?]))
        .collect::<Option<_>>()?;
    if tri.is_empty() || tri.iter().flatten().any(|i| *i >= pos.len()) {
        return None;
    }

    let donos = pedacos(&pos, &tri);
    let mut faces = std::collections::BTreeMap::<usize, usize>::new();
    for d in &donos {
        *faces.entry(*d).or_default() += 1;
    }
    let maior = faces.values().copied().max()? as f32;
    let fica = |d: &usize| faces[d] as f32 >= SOLTO * maior;
    let soltos = faces.keys().filter(|d| !fica(d)).count();
    let tri: Vec<[usize; 3]> = tri
        .into_iter()
        .zip(&donos)
        .filter(|(_, d)| fica(d))
        .map(|(t, _)| t)
        .collect();
    for (k, i) in tri.iter().flatten().enumerate() {
        let o = inicio + k * passo;
        g.bin[o..o + lado].copy_from_slice(&(*i as u32).to_le_bytes()[..lado]);
    }
    let acessor = p["indices"].as_u64()? as usize;
    g.json["accessors"][acessor]["count"] = json!(tri.len() * 3);
    if let Some(a) = g.json["accessors"][acessor].as_object_mut() {
        a.remove("min");
        a.remove("max");
    }

    let giro = aprumar(&pos, &tri);
    pos.iter_mut().for_each(|v| *v = giro * *v);
    let usados = || tri.iter().flatten().map(|i| pos[*i]);
    let min = usados().fold(Vec3::INFINITY, Vec3::min);
    let max = usados().fold(Vec3::NEG_INFINITY, Vec3::max);
    let base = Vec3::new(0.5 * (min.x + max.x), min.y, 0.5 * (min.z + max.z));
    pos.iter_mut().for_each(|v| *v -= base);
    g.por_vetores(&atributos["POSITION"], &pos)?;
    // Os limites são de todos os vértices, inclusive os que ficaram sem face.
    let lo = pos.iter().copied().fold(Vec3::INFINITY, Vec3::min);
    let hi = pos.iter().copied().fold(Vec3::NEG_INFINITY, Vec3::max);
    let a = atributos["POSITION"].as_u64()? as usize;
    g.json["accessors"][a]["min"] = json!(lo.to_array());
    g.json["accessors"][a]["max"] = json!(hi.to_array());
    if let Some(mut normais) = g.vetores(&atributos["NORMAL"]) {
        normais.iter_mut().for_each(|v| *v = giro * *v);
        g.por_vetores(&atributos["NORMAL"], &normais)?;
    }
    let graus = giro.to_axis_angle().1.to_degrees();
    Some((g.gravar(), Aprumado { soltos, graus }))
}

#[cfg(test)]
mod testes {
    use super::*;

    fn tom(amplitude: f32, segundos: f32) -> SampleBuffer {
        let n = (48_000.0 * segundos) as usize;
        let d = (0..n)
            .map(|i| amplitude * (i as f32 * 1000.0 * std::f32::consts::TAU / 48_000.0).sin())
            .collect();
        SampleBuffer::novo(48_000, 1, d).unwrap()
    }

    #[test]
    fn volume_igual_para_sons_diferentes() {
        // Referência da norma: seno de 1 kHz em escala cheia, num canal só, dá -3,01 LUFS.
        let uma_caixa = lufs(&tom(1.0, 2.0)).unwrap() - 10.0 * 2f64.log10();
        assert!((uma_caixa + 3.01).abs() < 0.1, "{uma_caixa}");
        // Música longa e baixa, efeito curto e alto.
        for b in [tom(0.03, 5.0), tom(0.9, 0.2)] {
            let (wav, _, depois) = volume_padrao(&em_wav(&b)).unwrap().unwrap();
            assert!((depois - LUFS_ALVO).abs() < 0.3, "{depois}");
            assert!(volume_padrao(&wav).unwrap().is_none(), "repetir não muda");
        }
        assert!(volume_padrao(&em_wav(&tom(0.0, 1.0))).unwrap().is_none());
    }

    #[test]
    fn picos_nao_estouram() {
        let mut d: Vec<f32> = tom(0.02, 3.0).dados().to_vec();
        for i in (0..d.len()).step_by(24_000) {
            d[i] = 0.8;
        }
        let b = SampleBuffer::novo(48_000, 1, d).unwrap();
        let (wav, ..) = volume_padrao(&em_wav(&b)).unwrap().unwrap();
        let n = SampleBuffer::decodificar(&wav, "x").unwrap();
        let pico = n.dados().iter().fold(0.0f32, |a, v| a.max(v.abs()));
        assert!(pico <= PICO_MAX + 0.001, "{pico}");
    }

    /// Caixa subdividida em `k`×`k` por face, girada, com uma lasca solta ao lado.
    /// `rugas` sobe e desce os pontos de dentro da base.
    fn caixa(giro: Quat, rugas: f32) -> Vec<u8> {
        let (mut pos, mut idx) = (Vec::<Vec3>::new(), Vec::<u32>::new());
        let k = 6;
        for (n, u) in [
            (Vec3::X, Vec3::Y),
            (Vec3::NEG_X, Vec3::Y),
            (Vec3::Y, Vec3::Z),
            (Vec3::NEG_Y, Vec3::Z),
            (Vec3::Z, Vec3::X),
            (Vec3::NEG_Z, Vec3::X),
        ] {
            let v = n.cross(u);
            for i in 0..k {
                for j in 0..k {
                    let em = |a: i32, b: i32| {
                        let f = |x: i32| x as f32 / k as f32 - 0.5;
                        let dentro = (1..k).contains(&a) && (1..k).contains(&b);
                        let r = if n == Vec3::NEG_Y && dentro {
                            rugas * if (a + b) % 2 == 0 { 1.0 } else { 0.0 }
                        } else {
                            0.0
                        };
                        giro * ((0.5 - r) * n + f(a) * u + f(b) * v)
                    };
                    let o = pos.len() as u32;
                    pos.extend([em(i, j), em(i + 1, j), em(i + 1, j + 1), em(i, j + 1)]);
                    idx.extend([o, o + 1, o + 2, o, o + 2, o + 3]);
                }
            }
        }
        let o = pos.len() as u32;
        pos.extend([
            Vec3::new(3.0, -2.0, 0.0),
            Vec3::new(3.1, -2.0, 0.0),
            Vec3::new(3.0, -1.9, 0.0),
        ]);
        idx.extend([o, o + 1, o + 2]);
        let mut bin: Vec<u8> = pos
            .iter()
            .flat_map(|p| p.to_array())
            .flat_map(f32::to_le_bytes)
            .collect();
        let corte = bin.len();
        bin.extend(idx.iter().flat_map(|i| i.to_le_bytes()));
        let json = json!({
            "asset": { "version": "2.0" }, "scenes": [{ "nodes": [0] }], "nodes": [{ "mesh": 0 }],
            "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0 }, "indices": 1 }] }],
            "buffers": [{ "byteLength": bin.len() }],
            "bufferViews": [
                { "buffer": 0, "byteLength": corte },
                { "buffer": 0, "byteOffset": corte, "byteLength": bin.len() - corte }
            ],
            "accessors": [
                { "bufferView": 0, "componentType": 5126, "count": pos.len(), "type": "VEC3" },
                { "bufferView": 1, "componentType": 5125, "count": idx.len(), "type": "SCALAR" }
            ]
        });
        Glb { json, bin }.gravar()
    }

    #[test]
    fn modelo_fica_em_pe_na_base_e_sem_lasca() {
        let (b, a) = aprumar_glb(&caixa(Quat::from_rotation_x(0.2), 0.0)).unwrap();
        assert_eq!(a.soltos, 1);
        assert!((a.graus - 0.2f32.to_degrees()).abs() < 0.5, "{}", a.graus);
        let g = Glb::ler(&b).unwrap();
        let v = g.vetores(&json!(0)).unwrap();
        let v = &v[..v.len() - 3];
        let min = v.iter().copied().fold(Vec3::INFINITY, Vec3::min);
        let max = v.iter().copied().fold(Vec3::NEG_INFINITY, Vec3::max);
        assert!((min - Vec3::new(-0.5, 0.0, -0.5)).length() < 0.01, "{min}");
        assert!((max - Vec3::new(0.5, 1.0, 0.5)).length() < 0.01, "{max}");
        // Base rugosa, como a do TripoSR.
        let (_, r) = aprumar_glb(&caixa(Quat::from_rotation_x(0.2), 0.05)).unwrap();
        assert!((r.graus - 0.2f32.to_degrees()).abs() < 3.0, "{}", r.graus);
        // De novo, nada a fazer; e uma peça tombada de propósito não é endireitada.
        assert_eq!(aprumar_glb(&b).unwrap().1, Aprumado::default());
        assert_eq!(
            aprumar_glb(&caixa(Quat::from_rotation_x(0.7), 0.0))
                .unwrap()
                .1
                .graus,
            0.0
        );
        assert!(aprumar_glb(b"nada").is_none());
    }
}
