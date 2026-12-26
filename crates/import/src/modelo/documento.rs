//! Leitura segura de glTF 2.0: contêiner GLB, JSON, buffers, compressão meshopt e acessores. Todo
//! índice e todo intervalo vindo do arquivo é conferido; nada aqui entra em pânico.

use super::{ler_limitado, limites};
use crate::ImportError;
use base64::Engine as _;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;

type Extensoes = BTreeMap<String, Value>;

macro_rules! json {
    ($($(#[$m:meta])* struct $nome:ident { $($(#[$mc:meta])* $campo:ident : $tipo:ty),* $(,)? })*) => {
        $(
            $(#[$m])*
            #[derive(Clone, Debug, Default, Deserialize)]
            #[serde(default, rename_all = "camelCase")]
            pub(super) struct $nome { $($(#[$mc])* pub $campo: $tipo),* }
        )*
    };
}

json! {
    struct Raiz {
        asset: Asset,
        extensions_required: Vec<String>,
        scene: Option<usize>,
        scenes: Vec<Cena>,
        nodes: Vec<NoJson>,
        meshes: Vec<MalhaJson>,
        materials: Vec<MaterialJson>,
        textures: Vec<TexturaJson>,
        images: Vec<ImagemJson>,
        samplers: Vec<AmostradorJson>,
        skins: Vec<PeleJson>,
        animations: Vec<AnimacaoJson>,
        extensions: Extensoes,
        accessors: Vec<AcessorJson>,
        buffer_views: Vec<VistaJson>,
        buffers: Vec<BufferJson>,
    }
    struct Asset { version: String, min_version: Option<String> }
    struct Cena { nodes: Vec<usize> }
    struct NoJson {
        name: Option<String>,
        children: Vec<usize>,
        mesh: Option<usize>,
        skin: Option<usize>,
        matrix: Option<[f32; 16]>,
        translation: Option<[f32; 3]>,
        rotation: Option<[f32; 4]>,
        scale: Option<[f32; 3]>,
        weights: Vec<f32>,
        extras: Value,
        extensions: Extensoes,
    }
    struct MalhaJson {
        name: Option<String>,
        primitives: Vec<PrimitivaJson>,
        weights: Vec<f32>,
        extras: Value,
    }
    struct LuzesJson { lights: Vec<LuzJson> }
    struct LuzJson {
        name: Option<String>,
        #[serde(rename = "type")]
        tipo: String,
        color: Option<[f32; 3]>,
        intensity: Option<f32>,
        range: Option<f32>,
        spot: Option<HolofoteJson>,
    }
    struct HolofoteJson { inner_cone_angle: Option<f32>, outer_cone_angle: Option<f32> }
    struct PrimitivaJson {
        attributes: BTreeMap<String, usize>,
        indices: Option<usize>,
        material: Option<usize>,
        mode: Option<u32>,
        targets: Vec<BTreeMap<String, usize>>,
        extensions: Extensoes,
    }
    struct MaterialJson {
        name: Option<String>,
        pbr_metallic_roughness: PbrJson,
        normal_texture: Option<UsoTextura>,
        occlusion_texture: Option<UsoTextura>,
        emissive_texture: Option<UsoTextura>,
        emissive_factor: Option<[f32; 3]>,
        alpha_mode: Option<String>,
        alpha_cutoff: Option<f32>,
        double_sided: bool,
        extensions: Extensoes,
    }
    struct PbrJson {
        base_color_factor: Option<[f32; 4]>,
        base_color_texture: Option<UsoTextura>,
        metallic_factor: Option<f32>,
        roughness_factor: Option<f32>,
        metallic_roughness_texture: Option<UsoTextura>,
    }
    struct EspecularJson {
        diffuse_factor: Option<[f32; 4]>,
        diffuse_texture: Option<UsoTextura>,
        glossiness_factor: Option<f32>,
        specular_glossiness_texture: Option<UsoTextura>,
    }
    struct UsoTextura {
        index: usize,
        tex_coord: usize,
        scale: Option<f32>,
        strength: Option<f32>,
        extensions: Extensoes,
    }
    struct TransformacaoUv {
        offset: Option<[f32; 2]>,
        rotation: Option<f32>,
        scale: Option<[f32; 2]>,
        tex_coord: Option<usize>,
    }
    struct TexturaJson {
        source: Option<usize>,
        sampler: Option<usize>,
        extensions: Extensoes,
    }
    struct ImagemJson {
        name: Option<String>,
        uri: Option<String>,
        buffer_view: Option<usize>,
    }
    struct AmostradorJson {
        mag_filter: Option<u32>,
        wrap_s: Option<u32>,
        wrap_t: Option<u32>,
    }
    struct PeleJson {
        name: Option<String>,
        joints: Vec<usize>,
        inverse_bind_matrices: Option<usize>,
    }
    struct AnimacaoJson {
        name: Option<String>,
        channels: Vec<CanalJson>,
        samplers: Vec<CurvaJson>,
    }
    struct CanalJson { sampler: usize, target: AlvoJson }
    struct AlvoJson { node: Option<usize>, path: String }
    struct CurvaJson { input: usize, output: usize, interpolation: Option<String> }
    struct AcessorJson {
        buffer_view: Option<usize>,
        byte_offset: usize,
        component_type: u32,
        normalized: bool,
        count: usize,
        #[serde(rename = "type")]
        tipo: String,
        sparse: Option<EsparsoJson>,
    }
    struct EsparsoJson { count: usize, indices: ParteEsparsa, values: ParteEsparsa }
    struct ParteEsparsa { buffer_view: usize, byte_offset: usize, component_type: u32 }
    struct VistaJson {
        buffer: usize,
        byte_offset: usize,
        byte_length: usize,
        byte_stride: Option<usize>,
        extensions: Extensoes,
    }
    struct BufferJson { uri: Option<String>, byte_length: usize, extensions: Extensoes }
    struct ComprimidoJson {
        buffer: usize,
        byte_offset: usize,
        byte_length: usize,
        byte_stride: usize,
        count: usize,
        mode: String,
        filter: Option<String>,
    }
}

pub(super) const MESHOPT: [&str; 2] = ["EXT_meshopt_compression", "KHR_meshopt_compression"];

/// Extensões que o importador entende ou pode ignorar sem estragar a malha (com aviso).
const ACEITAS: [&str; 22] = [
    "EXT_meshopt_compression",
    "KHR_meshopt_compression",
    "KHR_mesh_quantization",
    "KHR_texture_transform",
    "KHR_materials_unlit",
    "KHR_materials_emissive_strength",
    "KHR_materials_pbrSpecularGlossiness",
    "KHR_materials_ior",
    "KHR_materials_specular",
    "KHR_materials_clearcoat",
    "KHR_materials_transmission",
    "KHR_materials_volume",
    "KHR_materials_sheen",
    "KHR_materials_iridescence",
    "KHR_materials_anisotropy",
    "KHR_materials_dispersion",
    "KHR_materials_diffuse_transmission",
    "KHR_materials_variants",
    "KHR_lights_punctual",
    "KHR_animation_pointer",
    "KHR_node_visibility",
    "KHR_xmp_json_ld",
];

/// Lê uma extensão, se existir e tiver a forma esperada.
pub(super) fn extensao<T: DeserializeOwned>(e: &Extensoes, nome: &str) -> Option<T> {
    e.get(nome)
        .and_then(|v| serde_json::from_value(v.clone()).ok())
}

/// Documento com os dados binários já resolvidos.
pub(super) struct Documento<'a> {
    pub json: Raiz,
    nome: &'a str,
    base: Option<&'a Path>,
    raiz: Option<&'a Path>,
    buffers: Vec<Vec<u8>>,
    /// Vistas descomprimidas (meshopt), por índice.
    descomprimidas: BTreeMap<usize, Vec<u8>>,
}

fn u32_em(b: &[u8], i: usize) -> Option<u32> {
    b.get(i..i.checked_add(4)?)
        .and_then(|x| x.try_into().ok())
        .map(u32::from_le_bytes)
}

/// Separa o JSON e o bloco binário. `.gltf` é só JSON.
fn abrir_conteiner<'b>(nome: &str, bytes: &'b [u8]) -> Result<(&'b [u8], &'b [u8]), ImportError> {
    let erro = |m: &str| ImportError::modelo(nome, m);
    if !bytes.starts_with(b"glTF") {
        return Ok((bytes, &[]));
    }
    if u32_em(bytes, 4) != Some(2) {
        return Err(erro("GLB de versão não suportada (só a 2)"));
    }
    let total = u32_em(bytes, 8).ok_or_else(|| erro("GLB truncado"))? as usize;
    let corpo = bytes
        .get(..total)
        .ok_or_else(|| erro("GLB truncado: o arquivo é menor do que declara"))?;
    let (mut json, mut bin): (Option<&[u8]>, &[u8]) = (None, &[]);
    let mut i = 12usize;
    while let (Some(n), Some(tipo)) = (u32_em(corpo, i), u32_em(corpo, i + 4)) {
        let ini = i + 8;
        let bloco = ini
            .checked_add(n as usize)
            .and_then(|fim| corpo.get(ini..fim))
            .ok_or_else(|| erro("GLB com bloco truncado"))?;
        match tipo {
            0x4E4F_534A if json.is_none() => json = Some(bloco),
            0x004E_4942 if bin.is_empty() => bin = bloco,
            _ => {}
        }
        i = ini + n as usize;
    }
    json.map(|j| (j, bin))
        .ok_or_else(|| erro("GLB sem bloco JSON"))
}

/// Decodifica `%XX`.
pub(super) fn decodificar_uri(uri: &str) -> String {
    let b = uri.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |k: usize| b.get(k).and_then(|c| (*c as char).to_digit(16));
        if b[i] == b'%'
            && let (Some(a), Some(c)) = (hex(i + 1), hex(i + 2))
        {
            out.push((a * 16 + c) as u8);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// URIs externas de buffers e imagens, já decodificadas.
pub(super) fn arquivos_externos(nome: &str, bytes: &[u8]) -> Result<Vec<String>, ImportError> {
    let (json, _) = abrir_conteiner(nome, bytes)?;
    let r = ler_json(nome, json)?;
    Ok(r.buffers
        .into_iter()
        .map(|b| b.uri)
        .chain(r.images.into_iter().map(|i| i.uri))
        .flatten()
        .filter(|u| !u.starts_with("data:"))
        .map(|u| decodificar_uri(&u))
        .collect())
}

fn ler_json(nome: &str, json: &[u8]) -> Result<Raiz, ImportError> {
    if json.len() > limites::JSON {
        return Err(ImportError::modelo(nome, "JSON do glTF grande demais"));
    }
    serde_json::from_slice(json)
        .map_err(|e| ImportError::modelo(nome, format!("glTF inválido: {e}")))
}

fn bytes_componente(tipo: u32) -> Option<usize> {
    Some(match tipo {
        5120 | 5121 => 1,
        5122 | 5123 => 2,
        5125 | 5126 => 4,
        _ => return None,
    })
}

fn componentes(tipo: &str) -> Option<usize> {
    Some(match tipo {
        "SCALAR" => 1,
        "VEC2" => 2,
        "VEC3" => 3,
        "VEC4" | "MAT2" => 4,
        "MAT3" => 9,
        "MAT4" => 16,
        _ => return None,
    })
}

fn para_f32(b: &[u8], tipo: u32, normalizado: bool) -> f32 {
    let (v, maximo) = match (tipo, b) {
        (5120, [a]) => (f32::from(*a as i8), 127.0),
        (5121, [a]) => (f32::from(*a), 255.0),
        (5122, [a, c]) => (f32::from(i16::from_le_bytes([*a, *c])), 32767.0),
        (5123, [a, c]) => (f32::from(u16::from_le_bytes([*a, *c])), 65535.0),
        (5125, [a, c, d, e]) => (u32::from_le_bytes([*a, *c, *d, *e]) as f32, 4_294_967_295.0),
        (5126, [a, c, d, e]) => return f32::from_le_bytes([*a, *c, *d, *e]),
        _ => return 0.0,
    };
    if normalizado {
        (v / maximo).max(-1.0)
    } else {
        v
    }
}

fn para_u32(b: &[u8], tipo: u32) -> u32 {
    match (tipo, b) {
        (5121, [a]) => u32::from(*a),
        (5123, [a, c]) => u32::from(u16::from_le_bytes([*a, *c])),
        (5125, [a, c, d, e]) => u32::from_le_bytes([*a, *c, *d, *e]),
        _ => 0,
    }
}

impl<'a> Documento<'a> {
    pub fn abrir(
        bytes: &[u8],
        nome: &'a str,
        base: Option<&'a Path>,
        raiz: Option<&'a Path>,
    ) -> Result<Self, ImportError> {
        let (json, bin) = abrir_conteiner(nome, bytes)?;
        let json = ler_json(nome, json)?;
        let mut d = Self {
            json,
            nome,
            base,
            raiz,
            buffers: Vec::new(),
            descomprimidas: BTreeMap::new(),
        };
        d.conferir_versao()?;
        d.carregar_buffers(bin)?;
        d.descomprimir()?;
        Ok(d)
    }

    pub fn erro(&self, m: impl std::fmt::Display) -> ImportError {
        ImportError::modelo(self.nome, m)
    }

    fn conferir_versao(&self) -> Result<(), ImportError> {
        if !self.json.asset.version.starts_with("2.")
            || self
                .json
                .asset
                .min_version
                .as_deref()
                .is_some_and(|v| v != "2.0")
        {
            return Err(self.erro(format!(
                "versão de glTF não suportada: \"{}\" (só a 2.0)",
                self.json.asset.version
            )));
        }
        for e in &self.json.extensions_required {
            if ACEITAS.contains(&e.as_str()) {
                continue;
            }
            return Err(self.erro(match e.as_str() {
                "KHR_draco_mesh_compression" => {
                    "malha comprimida com Draco não é suportada: exporte sem Draco ou com meshopt"
                        .to_string()
                }
                "KHR_texture_basisu" => {
                    "texturas KTX2/Basis não são suportadas: exporte em PNG ou JPEG".to_string()
                }
                "EXT_texture_webp" | "EXT_texture_avif" => {
                    "texturas WebP e AVIF não são suportadas: exporte em PNG ou JPEG".to_string()
                }
                _ => format!("o arquivo exige a extensão {e}, que não é suportada"),
            }));
        }
        Ok(())
    }

    /// Lê uma URI: `data:` ou arquivo relativo, sem sair da raiz.
    pub fn ler_uri(&self, uri: &str) -> Result<Vec<u8>, ImportError> {
        if let Some(resto) = uri.strip_prefix("data:") {
            let (_, dados) = resto
                .split_once(";base64,")
                .ok_or_else(|| self.erro("URI de dados sem base64"))?;
            let dados = decodificar_uri(dados);
            return base64::engine::general_purpose::STANDARD
                .decode(dados.trim())
                .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(dados.trim()))
                .map_err(|e| self.erro(format!("base64 inválido: {e}")));
        }
        let texto = decodificar_uri(uri);
        let Some(base) = self.base else {
            return Err(self.erro(format!("referência externa sem pasta de origem: {texto}")));
        };
        let p = resolver(base, self.raiz.unwrap_or(base), &texto)
            .ok_or_else(|| self.erro(format!("referência fora do projeto: {texto}")))?;
        ler_limitado(&p, limites::ARQUIVO)
    }

    fn carregar_buffers(&mut self, bin: &[u8]) -> Result<(), ImportError> {
        let mut total = 0u64;
        let mut prontos = Vec::with_capacity(self.json.buffers.len());
        for (i, b) in self.json.buffers.iter().enumerate() {
            let dados = match &b.uri {
                Some(u) => self.ler_uri(u)?,
                None if i == 0 && !bin.is_empty() => bin.to_vec(),
                // buffer de reserva da compressão: só existe para quem não descomprime
                None if MESHOPT.iter().any(|m| b.extensions.contains_key(*m)) => Vec::new(),
                None if b.byte_length == 0 => Vec::new(),
                None => return Err(self.erro(format!("buffer {i} sem dados"))),
            };
            let reserva = b.uri.is_none() && dados.is_empty();
            if !reserva && dados.len() < b.byte_length {
                return Err(self.erro(format!(
                    "buffer {i} tem {} bytes, menos do que os {} declarados",
                    dados.len(),
                    b.byte_length
                )));
            }
            total += dados.len() as u64;
            if total > limites::DADOS {
                return Err(self.erro("dados binários grandes demais"));
            }
            prontos.push(dados);
        }
        self.buffers = prontos;
        Ok(())
    }

    fn fatia(&self, buffer: usize, ini: usize, n: usize) -> Result<&[u8], ImportError> {
        ini.checked_add(n)
            .and_then(|fim| self.buffers.get(buffer)?.get(ini..fim))
            .ok_or_else(|| self.erro("vista de buffer fora dos dados"))
    }

    fn descomprimir(&mut self) -> Result<(), ImportError> {
        let mut prontas = BTreeMap::new();
        let mut total = 0u64;
        for (i, v) in self.json.buffer_views.iter().enumerate() {
            let Some(c) = MESHOPT
                .iter()
                .find_map(|m| extensao::<ComprimidoJson>(&v.extensions, m))
            else {
                continue;
            };
            total = total.saturating_add((c.count as u64).saturating_mul(c.byte_stride as u64));
            if total > limites::DADOS {
                return Err(self.erro("dados comprimidos grandes demais"));
            }
            let bruto = self.fatia(c.buffer, c.byte_offset, c.byte_length)?;
            let pronto = descomprimir_vista(&c, bruto)
                .map_err(|e| self.erro(format!("vista {i} comprimida com meshopt: {e}")))?;
            prontas.insert(i, pronto);
        }
        self.descomprimidas = prontas;
        Ok(())
    }

    /// Bytes de uma vista.
    pub fn vista(&self, i: usize) -> Result<&[u8], ImportError> {
        if let Some(d) = self.descomprimidas.get(&i) {
            return Ok(d);
        }
        let v = self
            .json
            .buffer_views
            .get(i)
            .ok_or_else(|| self.erro(format!("vista {i} não existe")))?;
        self.fatia(v.buffer, v.byte_offset, v.byte_length)
    }

    /// Lê um acessor em `T`, com `n` componentes por elemento.
    fn ler<T: Copy + Default>(
        &self,
        i: usize,
        n: usize,
        converter: impl Fn(&[u8], &AcessorJson) -> T,
    ) -> Result<Vec<T>, ImportError> {
        let a = self
            .json
            .accessors
            .get(i)
            .ok_or_else(|| self.erro(format!("acessor {i} não existe")))?;
        let erro = |m: &str| self.erro(format!("acessor {i}: {m}"));
        let bc = bytes_componente(a.component_type).ok_or_else(|| erro("tipo inválido"))?;
        if componentes(&a.tipo) != Some(n) {
            return Err(erro(&format!("esperava {n} componentes, veio {}", a.tipo)));
        }
        let tamanho = bc * n;
        if a.count > limites::CHAVES {
            return Err(erro("elementos demais"));
        }
        let mut out = match a.buffer_view {
            Some(v) => {
                let dados = self.vista(v)?;
                let passo = self
                    .json
                    .buffer_views
                    .get(v)
                    .and_then(|v| v.byte_stride)
                    .filter(|p| *p > 0)
                    .unwrap_or(tamanho);
                if passo < tamanho {
                    return Err(erro("passo menor do que o elemento"));
                }
                let fim = match a.count {
                    0 => Some(0),
                    c => (c - 1)
                        .checked_mul(passo)
                        .and_then(|x| x.checked_add(a.byte_offset)?.checked_add(tamanho)),
                };
                if fim.is_none_or(|f| f > dados.len()) {
                    return Err(erro("passa do fim dos dados"));
                }
                let mut out = Vec::with_capacity(a.count * n);
                for e in 0..a.count {
                    let ini = a.byte_offset + e * passo;
                    for c in dados[ini..ini + tamanho].chunks_exact(bc) {
                        out.push(converter(c, a));
                    }
                }
                out
            }
            None => vec![T::default(); a.count * n],
        };
        if let Some(s) = &a.sparse {
            if s.count > a.count {
                return Err(erro("lista esparsa maior do que o acessor"));
            }
            let bi = bytes_componente(s.indices.component_type)
                .filter(|_| matches!(s.indices.component_type, 5121 | 5123 | 5125))
                .ok_or_else(|| erro("índice esparso inválido"))?;
            let trecho = |p: &ParteEsparsa, bytes: usize| -> Result<&[u8], ImportError> {
                let d = self.vista(p.buffer_view)?;
                p.byte_offset
                    .checked_add(s.count * bytes)
                    .and_then(|f| d.get(p.byte_offset..f))
                    .ok_or_else(|| erro("dados esparsos fora da vista"))
            };
            let indices = trecho(&s.indices, bi)?;
            let valores = trecho(&s.values, tamanho)?;
            for (ix, v) in indices.chunks_exact(bi).zip(valores.chunks_exact(tamanho)) {
                let e = para_u32(ix, s.indices.component_type) as usize;
                if e >= a.count {
                    return Err(erro("índice esparso fora do acessor"));
                }
                for (k, c) in v.chunks_exact(bc).enumerate() {
                    out[e * n + k] = converter(c, a);
                }
            }
        }
        Ok(out)
    }

    /// Valores reais, em sequência, `n` por elemento.
    pub fn reais(&self, i: usize, n: usize) -> Result<Vec<f32>, ImportError> {
        let v = self.ler(i, n, |b, a| para_f32(b, a.component_type, a.normalized))?;
        if v.iter().any(|x| !x.is_finite()) {
            return Err(self.erro(format!("acessor {i}: valor não finito")));
        }
        Ok(v)
    }

    /// Valores inteiros sem sinal, em sequência.
    pub fn inteiros(&self, i: usize, n: usize) -> Result<Vec<u32>, ImportError> {
        let tipo = self.json.accessors.get(i).map(|a| a.component_type);
        if tipo.is_some_and(|t| !matches!(t, 5121 | 5123 | 5125)) {
            return Err(self.erro(format!("acessor {i}: esperava inteiros sem sinal")));
        }
        self.ler(i, n, |b, a| para_u32(b, a.component_type))
    }

    /// Componentes por elemento de um acessor.
    pub fn largura(&self, i: usize) -> Option<usize> {
        self.json
            .accessors
            .get(i)
            .and_then(|a| componentes(&a.tipo))
    }
}

/// Confere vistas e acessores contra o tamanho real dos buffers. O crate `gltf`, usado na voxelização,
/// supõe que eles cabem e entraria em pânico.
pub(crate) fn conferir_intervalos(bytes: &[u8], tamanhos: &[usize]) -> Result<(), String> {
    let (json, _) = abrir_conteiner("", bytes).map_err(|e| e.to_string())?;
    let r = ler_json("", json).map_err(|e| e.to_string())?;
    let vista = |i: usize| -> Result<(usize, Option<usize>), String> {
        let v = r
            .buffer_views
            .get(i)
            .ok_or_else(|| format!("vista {i} não existe"))?;
        let cabe = v
            .byte_offset
            .checked_add(v.byte_length)
            .zip(tamanhos.get(v.buffer))
            .is_some_and(|(fim, t)| fim <= *t);
        cabe.then_some((v.byte_length, v.byte_stride.filter(|p| *p > 0)))
            .ok_or_else(|| format!("vista {i} fora dos dados"))
    };
    let cabe = |v: usize, ini: usize, n: usize, tamanho: usize| -> Result<bool, String> {
        let (total, passo) = vista(v)?;
        let passo = passo.unwrap_or(tamanho);
        Ok(n == 0
            || (passo >= tamanho
                && (n - 1)
                    .checked_mul(passo)
                    .and_then(|x| x.checked_add(ini)?.checked_add(tamanho))
                    .is_some_and(|fim| fim <= total)))
    };
    for (i, a) in r.accessors.iter().enumerate() {
        let erro = || format!("acessor {i} fora dos dados");
        let tamanho = bytes_componente(a.component_type)
            .zip(componentes(&a.tipo))
            .map(|(b, c)| b * c)
            .ok_or_else(erro)?;
        if a.count > limites::CHAVES {
            return Err(erro());
        }
        if let Some(v) = a.buffer_view
            && !cabe(v, a.byte_offset, a.count, tamanho)?
        {
            return Err(erro());
        }
        if let Some(s) = &a.sparse {
            let bi = bytes_componente(s.indices.component_type).ok_or_else(erro)?;
            if s.count > a.count
                || !cabe(s.indices.buffer_view, s.indices.byte_offset, s.count, bi)?
                || !cabe(s.values.buffer_view, s.values.byte_offset, s.count, tamanho)?
            {
                return Err(erro());
            }
        }
    }
    Ok(())
}

/// `base/uri`, recusando o que sai de `raiz`.
pub(super) fn resolver(base: &Path, raiz: &Path, uri: &str) -> Option<std::path::PathBuf> {
    use std::path::Component;
    let normal = |p: &Path| -> Option<std::path::PathBuf> {
        let mut out = std::path::PathBuf::new();
        for c in std::path::absolute(p).ok()?.components() {
            match c {
                Component::ParentDir => {
                    out.pop();
                }
                Component::CurDir => {}
                c => out.push(c),
            }
        }
        Some(out)
    };
    let uri = uri.replace('\\', "/");
    if uri.contains(':') || uri.starts_with('/') {
        return None;
    }
    let p = normal(&base.join(uri))?;
    p.starts_with(normal(raiz)?).then_some(p)
}

fn descomprimir_vista(c: &ComprimidoJson, bruto: &[u8]) -> Result<Vec<u8>, String> {
    use meshopt::encoding as m;
    let texto = |e: meshopt::Error| e.to_string();
    let filtro = c.filter.as_deref().unwrap_or("NONE");
    match c.mode.as_str() {
        "ATTRIBUTES" => {}
        "TRIANGLES" | "INDICES" => {
            let triangulos = c.mode == "TRIANGLES";
            if triangulos && !c.count.is_multiple_of(3) {
                return Err("quantidade de índices não é múltipla de 3".into());
            }
            return match (c.byte_stride, triangulos) {
                (2, true) => m::decode_index_buffer::<u16>(bruto, c.count).map(|v| em_bytes(&v)),
                (4, true) => m::decode_index_buffer::<u32>(bruto, c.count).map(|v| em_bytes(&v)),
                (2, false) => m::decode_index_sequence::<u16>(bruto, c.count).map(|v| em_bytes(&v)),
                (4, false) => m::decode_index_sequence::<u32>(bruto, c.count).map(|v| em_bytes(&v)),
                _ => return Err("passo de índice inválido".into()),
            }
            .map_err(texto);
        }
        outro => return Err(format!("modo desconhecido {outro}")),
    }
    macro_rules! atributos {
        ($($n:literal)*) => {
            match c.byte_stride {
                $(x if x == $n * 4 => {
                    m::decode_vertex_buffer::<[u32; $n]>(bruto, c.count).map(|v| em_bytes(&v))
                })*
                _ => return Err(format!("passo {} não suportado", c.byte_stride)),
            }
        };
    }
    let bytes = atributos!(1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31 32)
        .map_err(texto)?;
    fn de_bytes<T: bytemuck::Pod>(b: &[u8]) -> Vec<T> {
        bytemuck::pod_collect_to_vec(b)
    }
    Ok(match (filtro, c.byte_stride) {
        ("NONE", _) => bytes,
        ("OCTAHEDRAL", 4) => {
            let mut v = de_bytes::<[i8; 4]>(&bytes);
            m::decode_filter_oct(&mut v);
            em_bytes(&v)
        }
        ("OCTAHEDRAL", 8) => {
            let mut v = de_bytes::<[i16; 4]>(&bytes);
            m::decode_filter_oct(&mut v);
            em_bytes(&v)
        }
        ("QUATERNION", 8) => {
            let mut v = de_bytes::<[i16; 4]>(&bytes);
            m::decode_filter_quat(&mut v);
            em_bytes(&v)
        }
        ("EXPONENTIAL", _) => {
            // cada componente é independente
            let mut v = de_bytes::<[u32; 1]>(&bytes);
            m::decode_filter_exp(&mut v);
            em_bytes(&v)
        }
        ("COLOR", 4) => {
            let mut v = de_bytes::<[u8; 4]>(&bytes);
            m::decode_filter_color(&mut v);
            em_bytes(&v)
        }
        ("COLOR", 8) => {
            let mut v = de_bytes::<[u16; 4]>(&bytes);
            m::decode_filter_color(&mut v);
            em_bytes(&v)
        }
        (f, p) => return Err(format!("filtro {f} com passo {p} não suportado")),
    })
}

fn em_bytes<T: bytemuck::Pod>(v: &[T]) -> Vec<u8> {
    bytemuck::cast_slice(v).to_vec()
}
