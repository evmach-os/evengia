//! glTF e GLB → [`visual::Modelo`].

use super::documento::{
    AnimacaoJson, Documento, EspecularJson, LuzesJson, MalhaJson, MaterialJson, TransformacaoUv,
    UsoTextura, extensao,
};
use super::{limites, malha, textura};
use crate::ImportError;
use glam::{Mat4, Quat, Vec2, Vec3, Vec4};
use rayon::prelude::*;
use sim_core::Transform;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::collections::btree_map::Entry;
use std::path::Path;
use visual::{
    CanaisUv, Canal, Clipe, DeltaForma, Esqueleto, FORMAS_MAX, FormaExpressao, Interpolacao,
    LuzModelo, MaterialVisual, Modelo, ModoAlfa, No, Parte, Textura, TipoLuz, Valores,
};

pub(super) struct Resultado {
    pub modelo: Modelo,
    pub avisos: Vec<String>,
}

/// Deslocamento menor do que isto é ruído de exportação.
const DESLOCAMENTO_MIN: f32 = 1e-6;

/// Conjunto de UV e transformação: cada combinação diferente vira um canal.
#[derive(Clone, Copy, Debug, PartialEq)]
struct FonteUv {
    conjunto: usize,
    deslocamento: Vec2,
    escala: Vec2,
    rotacao: f32,
}

impl FonteUv {
    fn do_uso(u: &UsoTextura) -> Self {
        let t: TransformacaoUv =
            extensao(&u.extensions, "KHR_texture_transform").unwrap_or_default();
        Self {
            conjunto: t.tex_coord.unwrap_or(u.tex_coord),
            deslocamento: Vec2::from_array(t.offset.unwrap_or([0.0, 0.0])),
            escala: Vec2::from_array(t.scale.unwrap_or([1.0, 1.0])),
            rotacao: t.rotation.unwrap_or(0.0),
        }
    }

    fn neutra(&self) -> bool {
        self.deslocamento == Vec2::ZERO && self.escala == Vec2::ONE && self.rotacao == 0.0
    }

    fn aplicar(&self, uv: Vec2) -> Vec2 {
        if self.neutra() {
            return uv;
        }
        let (s, c) = self.rotacao.sin_cos();
        let e = uv * self.escala;
        Vec2::new(c * e.x + s * e.y, c * e.y - s * e.x) + self.deslocamento
    }
}

/// Textura pedida: imagem, espaço de cor e amostragem.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct PedidoTextura {
    imagem: usize,
    srgb: bool,
    repetir: bool,
    espelhar: bool,
    pixelada: bool,
}

/// Malha lida, antes dos níveis de detalhe.
struct Lida {
    nome: String,
    partes: Vec<Parte>,
    formas: Vec<FormaExpressao>,
}

struct Importador<'a> {
    doc: Documento<'a>,
    avisos: Vec<String>,
    pedidos: Vec<PedidoTextura>,
    fontes: Vec<Vec<FonteUv>>,
    vertices: usize,
    indices: usize,
    chaves: usize,
    deslocamentos: usize,
}

pub(super) fn importar(
    bytes: &[u8],
    nome: &str,
    base: Option<&Path>,
    raiz: Option<&Path>,
) -> Result<Resultado, ImportError> {
    let doc = Documento::abrir(bytes, nome, base, raiz)?;
    let mut i = Importador {
        doc,
        avisos: Vec::new(),
        pedidos: Vec::new(),
        fontes: Vec::new(),
        vertices: 0,
        indices: 0,
        chaves: 0,
        deslocamentos: 0,
    };
    let modelo = i.importar(nome)?;
    Ok(Resultado {
        modelo,
        avisos: i.avisos,
    })
}

fn dedup_nome(nome: String, usados: &mut BTreeMap<String, u32>) -> String {
    let n = usados.entry(nome.to_lowercase()).or_insert(0);
    *n += 1;
    if *n == 1 { nome } else { format!("{nome}_{n}") }
}

/// Termina em `_lodN`: nome da malha principal e N.
pub(crate) fn nome_lod(nome: &str) -> Option<(&str, u32)> {
    let i = nome.to_ascii_lowercase().rfind("_lod")?;
    let n: u32 = nome.get(i + 4..)?.parse().ok()?;
    Some((nome.get(..i)?, n))
}

impl Importador<'_> {
    fn erro(&self, m: impl std::fmt::Display) -> ImportError {
        self.doc.erro(m)
    }

    fn avisar(&mut self, m: impl Into<String>) {
        let m = m.into();
        if !self.avisos.contains(&m) {
            self.avisos.push(m);
        }
    }

    fn importar(&mut self, nome: &str) -> Result<Modelo, ImportError> {
        let materiais = self.materiais()?;
        let texturas = self.texturas()?;
        let (mut nos, novo_no) = self.nos()?;
        let (esqueletos, ordem_juntas) = self.peles(&novo_no)?;

        // uma malha por par (malha, pele): a ordem das juntas muda com a pele
        let mut malhas = Vec::new();
        let mut feitas: BTreeMap<(usize, Option<usize>), Option<u32>> = BTreeMap::new();
        let origem: Vec<(usize, usize)> = novo_no
            .iter()
            .enumerate()
            .filter_map(|(velho, novo)| novo.map(|n| (n, velho)))
            .collect::<BTreeMap<_, _>>()
            .into_iter()
            .collect();
        for (novo, velho) in origem {
            let no = &self.doc.json.nodes[velho];
            let Some(m) = no.mesh else { continue };
            // volume de gatilho ou marcador: fica o nó, sem a malha
            if super::CHAVES_MARCADOR
                .iter()
                .any(|c| no.extras.get(c).is_some())
            {
                continue;
            }
            let pele = no.skin;
            if pele.is_some_and(|s| s >= esqueletos.len()) {
                return Err(self.erro(format!("nó {velho}: pele inexistente")));
            }
            let feita = match feitas.get(&(m, pele)) {
                Some(f) => *f,
                None => {
                    let partes =
                        self.partes(m, pele.map(|s| ordem_juntas[s].as_slice()), &materiais)?;
                    let f = (!partes.is_empty()).then_some(malhas.len() as u32);
                    if f.is_some() {
                        let nome = self.doc.json.meshes[m]
                            .name
                            .clone()
                            .unwrap_or_else(|| nos[novo].nome.clone());
                        let formas = self.formas(m, &partes)?;
                        malhas.push(Lida {
                            nome,
                            partes,
                            formas,
                        });
                    }
                    feitas.insert((m, pele), f);
                    f
                }
            };
            nos[novo].malha = feita;
            nos[novo].esqueleto = feita.and(pele).map(|s| s as u32);
            let pesos = &self.doc.json.nodes[velho].weights;
            if let Some(f) = feita
                && pesos.len() == malhas[f as usize].formas.len()
            {
                nos[novo].pesos.clone_from(pesos);
            }
        }
        let malhas = self.montar_malhas(malhas, &mut nos);
        let clipes = self.clipes(&novo_no)?;
        let luzes = self.luzes(&novo_no, &mut nos)?;

        let mut modelo = Modelo {
            nome: nome_exibicao(nome),
            malhas,
            materiais,
            texturas,
            nos,
            esqueletos,
            clipes,
            luzes,
            ..Modelo::default()
        };
        modelo.girar_frente();
        modelo.limites = malha::limites_do_modelo(&modelo);
        modelo.validar().map_err(|e| self.erro(e))?;
        Ok(modelo)
    }

    /// Junta os nós `nome_lodN` como níveis da malha `nome` e gera os níveis das demais.
    fn montar_malhas(&mut self, malhas: Vec<Lida>, nos: &mut [No]) -> Vec<visual::Malha> {
        let mut niveis: BTreeMap<u32, BTreeMap<u32, u32>> = BTreeMap::new();
        let mut soltar = Vec::new();
        let chave = |no: &No, nome: &str| (no.pai, no.esqueleto, nome.to_ascii_lowercase());
        let mut principais = BTreeMap::new();
        for (i, no) in nos.iter().enumerate().filter(|(_, n)| n.malha.is_some()) {
            let nome = match nome_lod(&no.nome) {
                Some((base, 0)) => base,
                Some(_) => continue,
                None => &no.nome,
            };
            principais.entry(chave(no, nome)).or_insert(i);
        }
        for (i, no) in nos.iter().enumerate() {
            let (Some(m), Some((base, n))) = (no.malha, nome_lod(&no.nome)) else {
                continue;
            };
            let Some(p) = principais
                .get(&chave(no, base))
                .filter(|_| n > 0)
                .map(|p| &nos[*p])
            else {
                continue;
            };
            if p.local != no.local {
                self.avisar(format!(
                    "{}: nível de detalhe com transformação diferente da malha principal, ficou como nó próprio",
                    no.nome
                ));
                continue;
            }
            if let Some(alvo) = p.malha.filter(|a| *a != m) {
                niveis.entry(alvo).or_default().insert(n, m);
                soltar.push(i);
            }
        }
        for i in soltar {
            nos[i].malha = None;
            nos[i].esqueleto = None;
            nos[i].pesos.clear();
        }
        let citadas: std::collections::BTreeSet<u32> =
            niveis.values().flat_map(|n| n.values().copied()).collect();
        let feitas: Vec<(visual::Malha, Vec<String>)> = (0..malhas.len())
            .into_par_iter()
            .map(|i| {
                let m = &malhas[i];
                let prontos = match niveis.get(&(i as u32)) {
                    Some(n) => Some(
                        n.values()
                            .map(|k| casar_formas(&malhas[*k as usize], &m.formas))
                            .collect(),
                    ),
                    // já é nível de outra: não precisa de níveis próprios
                    None if citadas.contains(&(i as u32)) => Some(Vec::new()),
                    None => None,
                };
                malha::montar(m.nome.clone(), m.partes.clone(), m.formas.clone(), prontos)
            })
            .collect();
        let mut prontas = Vec::with_capacity(feitas.len());
        for (m, avisos) in feitas {
            avisos.into_iter().for_each(|a| self.avisar(a));
            prontas.push(m);
        }
        // tira as malhas que viraram nível e ninguém mais desenha
        let usadas: std::collections::BTreeSet<u32> = nos.iter().filter_map(|n| n.malha).collect();
        let mut novo = BTreeMap::new();
        let mut out = Vec::new();
        for (i, m) in prontas.into_iter().enumerate() {
            if usadas.contains(&(i as u32)) {
                novo.insert(i as u32, out.len() as u32);
                out.push(m);
            }
        }
        for n in nos.iter_mut() {
            n.malha = n.malha.and_then(|m| novo.get(&m).copied());
        }
        out
    }

    // ---- hierarquia ----

    /// Nós com o pai antes do filho, e o novo índice de cada nó do arquivo.
    fn nos(&mut self) -> Result<(Vec<No>, Vec<Option<usize>>), ImportError> {
        let n = self.doc.json.nodes.len();
        if n > limites::NOS {
            return Err(self.erro("nós demais"));
        }
        let mut pai = vec![None; n];
        for (i, no) in self.doc.json.nodes.iter().enumerate() {
            for f in &no.children {
                match pai.get_mut(*f) {
                    Some(p @ None) => *p = Some(i),
                    Some(_) => return Err(self.erro(format!("nó {f} com dois pais"))),
                    None => return Err(self.erro(format!("nó {i}: filho inexistente"))),
                }
            }
        }
        // cena padrão, mais a árvore das juntas (há arquivo com a armação fora da cena)
        let mut raizes: Vec<usize> =
            match self.doc.json.scenes.get(self.doc.json.scene.unwrap_or(0)) {
                Some(c) => c.nodes.clone(),
                None => (0..n).filter(|i| pai[*i].is_none()).collect(),
            };
        if raizes.iter().any(|r| *r >= n) {
            return Err(self.erro("cena com nó inexistente"));
        }
        let mut subido = vec![false; n];
        for j in self.doc.json.skins.iter().flat_map(|s| &s.joints) {
            let mut i = *j;
            if i >= n {
                return Err(self.erro("pele com junta inexistente"));
            }
            // cada nó é subido uma vez só (e um ciclo para aqui)
            while !subido[i] {
                subido[i] = true;
                match pai[i] {
                    Some(p) => i = p,
                    None => raizes.push(i),
                }
            }
        }
        let mut novo = vec![None; n];
        let mut ordem: Vec<usize> = Vec::new();
        let mut pilha: Vec<usize> = raizes.into_iter().rev().collect();
        while let Some(i) = pilha.pop() {
            if novo[i].is_some() {
                continue;
            }
            novo[i] = Some(ordem.len());
            ordem.push(i);
            pilha.extend(self.doc.json.nodes[i].children.iter().rev());
        }
        // com um pai só por nó, um ciclo não tem raiz e não é alcançado pela cena, a não ser que ela
        // aponte para dentro dele: o pai apareceria depois do filho
        let mut out = Vec::with_capacity(ordem.len());
        let mut inclinados = false;
        for (k, i) in ordem.iter().enumerate() {
            let j = &self.doc.json.nodes[*i];
            let pai_novo = pai[*i].and_then(|p| novo[p]);
            if pai_novo.is_some_and(|p| p >= k) {
                return Err(self.erro("hierarquia de nós com ciclo"));
            }
            let local = match j.matrix {
                Some(m) => {
                    let m = Mat4::from_cols_array(&m);
                    let t = de_matriz(&m);
                    let volta =
                        Mat4::from_scale_rotation_translation(t.scale, t.rotation, t.translation);
                    inclinados |= !volta.abs_diff_eq(m, 1e-3 * (1.0 + t.scale.max_element().abs()));
                    t
                }
                None => Transform {
                    translation: Vec3::from_array(j.translation.unwrap_or([0.0; 3])),
                    rotation: normalizar(Quat::from_array(
                        j.rotation.unwrap_or([0.0, 0.0, 0.0, 1.0]),
                    )),
                    scale: Vec3::from_array(j.scale.unwrap_or([1.0; 3])),
                },
            };
            if !local.translation.is_finite() || !local.scale.is_finite() {
                return Err(self.erro(format!("nó {i}: transformação não finita")));
            }
            out.push(No {
                nome: j.name.clone().unwrap_or_else(|| format!("no_{i}")),
                pai: pai_novo.map(|p| p as u32),
                local,
                malha: None,
                esqueleto: None,
                luz: None,
                pesos: Vec::new(),
            });
        }
        if inclinados {
            self.avisar(
                "há nó com inclinação (matriz não ortogonal): ficou a aproximação mais próxima",
            );
        }
        Ok((out, novo))
    }

    /// Esqueletos com as juntas em ordem de hierarquia, e a nova posição de cada junta do arquivo.
    fn peles(
        &self,
        novo_no: &[Option<usize>],
    ) -> Result<(Vec<Esqueleto>, Vec<Vec<u16>>), ImportError> {
        let mut out = Vec::new();
        let mut ordens = Vec::new();
        for (i, s) in self.doc.json.skins.iter().enumerate() {
            let n = s.joints.len();
            if n == 0 || n > usize::from(u16::MAX) {
                return Err(self.erro(format!("pele {i} com {n} juntas")));
            }
            let inversas = match s.inverse_bind_matrices {
                Some(a) => {
                    let v = self.doc.reais(a, 16)?;
                    if v.len() < n * 16 {
                        return Err(self.erro(format!("pele {i}: matrizes de menos")));
                    }
                    v.as_chunks::<16>()
                        .0
                        .iter()
                        .map(Mat4::from_cols_array)
                        .collect()
                }
                None => vec![Mat4::IDENTITY; n],
            };
            // (novo nó, posição no arquivo)
            let mut juntas: Vec<(usize, usize)> = s
                .joints
                .iter()
                .enumerate()
                .filter_map(|(k, j)| novo_no.get(*j).copied().flatten().map(|x| (x, k)))
                .collect();
            juntas.sort_unstable();
            if juntas.len() != n || juntas.windows(2).any(|w| w[0].0 == w[1].0) {
                return Err(self.erro(format!("pele {i}: juntas repetidas ou inexistentes")));
            }
            let mut ordem = vec![0u16; n];
            for (nova, (_, velha)) in juntas.iter().enumerate() {
                ordem[*velha] = nova as u16;
            }
            out.push(Esqueleto {
                nome: s.name.clone().unwrap_or_else(|| format!("esqueleto_{i}")),
                juntas: juntas.iter().map(|(x, _)| *x as u32).collect(),
                inversas: juntas.iter().map(|(_, k)| inversas[*k]).collect(),
            });
            ordens.push(ordem);
        }
        Ok((out, ordens))
    }

    /// Luzes do arquivo, presas aos nós.
    fn luzes(
        &mut self,
        novo_no: &[Option<usize>],
        nos: &mut [No],
    ) -> Result<Vec<LuzModelo>, ImportError> {
        const EXT: &str = "KHR_lights_punctual";
        let Some(lista) = extensao::<LuzesJson>(&self.doc.json.extensions, EXT) else {
            return Ok(Vec::new());
        };
        if lista.lights.len() > limites::LUZES {
            return Err(self.erro("luzes demais"));
        }
        let mut luzes = Vec::with_capacity(lista.lights.len());
        for (i, l) in lista.lights.into_iter().enumerate() {
            let nome = l.name.unwrap_or_else(|| format!("luz_{i}"));
            let tipo = match l.tipo.as_str() {
                "directional" => TipoLuz::Direcional,
                "point" => TipoLuz::Ponto,
                "spot" => {
                    let c = l.spot.unwrap_or_default();
                    let externo = c
                        .outer_cone_angle
                        .unwrap_or(std::f32::consts::FRAC_PI_4)
                        .clamp(1e-3, std::f32::consts::FRAC_PI_2);
                    TipoLuz::Holofote {
                        interno: c.inner_cone_angle.unwrap_or(0.0).clamp(0.0, externo),
                        externo,
                    }
                }
                t => return Err(self.erro(format!("{nome}: tipo de luz desconhecido: {t}"))),
            };
            luzes.push(LuzModelo {
                nome,
                tipo,
                cor: Vec3::from_array(l.color.unwrap_or([1.0; 3])).max(Vec3::ZERO),
                intensidade: l.intensity.unwrap_or(1.0).max(0.0),
                alcance: l.range.filter(|a| *a > 0.0),
                // no glTF a luz aponta para -Z do nó; o giro da frente ajusta
                direcao: Vec3::NEG_Z,
            });
        }
        for (velho, novo) in novo_no.iter().enumerate() {
            let (Some(novo), Some(l)) = (novo, self.doc.json.nodes[velho].extensions.get(EXT))
            else {
                continue;
            };
            let i = l
                .get("light")
                .and_then(serde_json::Value::as_u64)
                .filter(|i| (*i as usize) < luzes.len())
                .ok_or_else(|| self.erro(format!("nó {velho}: luz inexistente")))?;
            nos[*novo].luz = Some(i as u32);
        }
        Ok(luzes)
    }

    // ---- malhas ----

    /// Quantidade de formas de uma malha do arquivo.
    fn quantas_formas(j: &MalhaJson) -> usize {
        j.primitives
            .iter()
            .map(|p| p.targets.len())
            .max()
            .unwrap_or(0)
    }

    /// Nomes (de `extras.targetNames`, como gravam o Blender e os demais) e pesos iniciais.
    fn formas(
        &mut self,
        malha: usize,
        partes: &[Parte],
    ) -> Result<Vec<FormaExpressao>, ImportError> {
        let n = partes.first().map_or(0, |p| p.formas.len());
        let j = &self.doc.json.meshes[malha];
        let nomes = j.extras.get("targetNames").and_then(|v| v.as_array());
        let mut usados = BTreeMap::new();
        let formas: Vec<FormaExpressao> = (0..n)
            .map(|i| FormaExpressao {
                nome: dedup_nome(
                    nomes
                        .and_then(|v| v.get(i)?.as_str())
                        .map_or_else(|| format!("forma_{i}"), String::from),
                    &mut usados,
                ),
                peso: j.weights.get(i).copied().unwrap_or(0.0),
                alcance: 0.0,
            })
            .collect();
        if formas.iter().any(|f| !f.peso.is_finite()) {
            return Err(self.erro("peso de forma não finito"));
        }
        Ok(formas)
    }

    /// Deslocamentos de uma forma, só dos vértices que se mexem.
    fn deslocamentos(
        &mut self,
        alvo: &BTreeMap<String, usize>,
        n: usize,
        nome: &str,
    ) -> Result<DeltaForma, ImportError> {
        self.deslocamentos += n;
        if self.deslocamentos > limites::DESLOCAMENTOS {
            return Err(self.erro(format!("{nome}: formas de expressão grandes demais")));
        }
        let ler = |atributo: &str| -> Result<Vec<Vec3>, ImportError> {
            let Some(a) = alvo.get(atributo) else {
                return Ok(Vec::new());
            };
            let v = vetores3(&self.doc.reais(*a, 3)?);
            (v.len() == n)
                .then_some(v)
                .ok_or_else(|| self.erro(format!("{nome}: {atributo} da forma com tamanho errado")))
        };
        let (pos, nor, tan) = (ler("POSITION")?, ler("NORMAL")?, ler("TANGENT")?);
        let mut d = DeltaForma::default();
        for v in 0..n {
            let em = |l: &[Vec3]| l.get(v).copied().unwrap_or(Vec3::ZERO);
            let (p, q, t) = (em(&pos), em(&nor), em(&tan));
            if [p, q, t]
                .iter()
                .all(|x| x.abs().max_element() < DESLOCAMENTO_MIN)
            {
                continue;
            }
            d.vertices.push(v as u32);
            d.posicoes.push(p);
            if !nor.is_empty() {
                d.normais.push(q);
            }
            if !tan.is_empty() {
                d.tangentes.push(t);
            }
        }
        Ok(d)
    }

    fn partes(
        &mut self,
        malha: usize,
        ordem_juntas: Option<&[u16]>,
        materiais: &[MaterialVisual],
    ) -> Result<Vec<Parte>, ImportError> {
        let j = self
            .doc
            .json
            .meshes
            .get(malha)
            .cloned()
            .ok_or_else(|| self.erro(format!("malha {malha} não existe")))?;
        let nome = j.name.clone().unwrap_or_else(|| format!("malha_{malha}"));
        let formas = Self::quantas_formas(&j);
        if formas > FORMAS_MAX {
            return Err(self.erro(format!(
                "{nome}: {formas} formas de expressão passam do limite de {FORMAS_MAX}"
            )));
        }
        let mut partes = Vec::new();
        for (k, p) in j.primitives.iter().enumerate() {
            if p.extensions.contains_key("KHR_draco_mesh_compression") {
                return Err(self.erro(format!(
                    "{nome}: malha comprimida com Draco não é suportada, exporte sem Draco ou com meshopt"
                )));
            }
            let modo = p.mode.unwrap_or(4);
            if modo < 4 {
                self.avisar(format!("{nome}: pontos e linhas não são desenhados"));
                continue;
            }
            let Some(pos) = p.attributes.get("POSITION") else {
                self.avisar(format!("{nome}: parte {k} sem posições"));
                continue;
            };
            let posicoes: Vec<Vec3> = vetores3(&self.doc.reais(*pos, 3)?);
            let n = posicoes.len();
            self.vertices += n;
            let brutos = match p.indices {
                Some(i) => self.doc.inteiros(i, 1)?,
                None => (0..n as u32).collect(),
            };
            if brutos.iter().any(|i| *i as usize >= n) {
                return Err(self.erro(format!("{nome}: índice fora da malha")));
            }
            let indices = triangular(modo, &brutos)
                .ok_or_else(|| self.erro(format!("{nome}: modo de desenho {modo} desconhecido")))?;
            self.indices += indices.len();
            if self.vertices > limites::VERTICES || self.indices > limites::INDICES {
                return Err(self.erro("malha grande demais: reduza os triângulos"));
            }
            if indices.is_empty() {
                continue;
            }
            if p.material.is_some_and(|m| m >= materiais.len()) {
                return Err(self.erro(format!("{nome}: material inexistente")));
            }
            let mut parte = Parte {
                material: p.material.map(|m| m as u32),
                posicoes,
                indices,
                ..Parte::default()
            };
            let conferir = |tamanho: usize, atributo: &str| {
                (tamanho == n)
                    .then_some(())
                    .ok_or_else(|| self.erro(format!("{nome}: {atributo} com tamanho errado")))
            };
            if let Some(a) = p.attributes.get("NORMAL") {
                parte.normais = vetores3(&self.doc.reais(*a, 3)?)
                    .into_iter()
                    .map(|v| v.normalize_or(Vec3::Y))
                    .collect();
                conferir(parte.normais.len(), "NORMAL")?;
            }
            if let Some(a) = p.attributes.get("COLOR_0") {
                parte.cores = match self.doc.largura(*a) {
                    Some(3) => vetores3(&self.doc.reais(*a, 3)?)
                        .into_iter()
                        .map(|v| v.extend(1.0))
                        .collect(),
                    _ => vetores4(&self.doc.reais(*a, 4)?),
                };
                conferir(parte.cores.len(), "COLOR_0")?;
            }

            // canais de UV pedidos pelo material; sem textura, o conjunto 0 como está
            let padrao = [FonteUv {
                conjunto: 0,
                deslocamento: Vec2::ZERO,
                escala: Vec2::ONE,
                rotacao: 0.0,
            }];
            let fontes: Cow<'_, [FonteUv]> = match p.material.map(|m| &self.fontes[m]) {
                Some(f) if !f.is_empty() => Cow::Owned(f.clone()),
                _ => Cow::Borrowed(&padrao),
            };
            let tem_uv = p.attributes.keys().any(|a| a.starts_with("TEXCOORD_"));
            let mut faltou = None;
            if tem_uv {
                for (c, f) in fontes.iter().enumerate() {
                    let uvs: Vec<Vec2> = match p.attributes.get(&format!("TEXCOORD_{}", f.conjunto))
                    {
                        Some(a) => self
                            .doc
                            .reais(*a, 2)?
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .map(|v| f.aplicar(Vec2::from_array(*v)))
                            .collect(),
                        None => {
                            faltou = Some(f.conjunto);
                            vec![Vec2::ZERO; n]
                        }
                    };
                    conferir(uvs.len(), "TEXCOORD")?;
                    if uvs.iter().any(|v| !v.is_finite()) {
                        return Err(self.erro(format!("{nome}: UV não finita")));
                    }
                    if c == 0 {
                        parte.uvs = uvs;
                    } else {
                        parte.uvs_extras.push(uvs);
                    }
                }
            }
            let canal_normal = p.material.map_or(0, |m| materiais[m].canais_uv.normal);
            // a tangente do arquivo vale para a UV original: com rotação ou espelho, é refeita
            let tangente_vale = fontes
                .get(canal_normal as usize)
                .is_none_or(|f| f.rotacao == 0.0 && f.escala.min_element() > 0.0);
            if let Some(a) = p.attributes.get("TANGENT")
                && tangente_vale
                && !parte.normais.is_empty()
            {
                parte.tangentes = vetores4(&self.doc.reais(*a, 4)?)
                    .into_iter()
                    .map(|t| {
                        let v = t.truncate().normalize_or(Vec3::X);
                        v.extend(if t.w < 0.0 { -1.0 } else { 1.0 })
                    })
                    .collect();
                conferir(parte.tangentes.len(), "TANGENT")?;
            }
            if let Some(ordem) = ordem_juntas {
                let (juntas, pesos) = self.pesos(&p.attributes, n, ordem, &nome)?;
                parte.juntas = juntas;
                parte.pesos = pesos;
            }
            if let Some(c) = faltou {
                self.avisar(format!(
                    "{nome}: o material pede TEXCOORD_{c}, que a malha não tem"
                ));
            }
            for i in 0..formas {
                // parte com menos formas do que as outras: as que faltam não a mexem
                let d = match p.targets.get(i) {
                    Some(alvo) => self.deslocamentos(alvo, n, &nome)?,
                    None => DeltaForma::default(),
                };
                parte.formas.push(d);
            }
            if parte.normais.is_empty() {
                // a mudança das normais só vale junto com as normais do arquivo
                for f in &mut parte.formas {
                    f.normais.clear();
                    f.tangentes.clear();
                }
                malha::gerar_normais(&mut parte);
            }
            malha::completar_normais_das_formas(&mut parte);
            partes.push(parte);
        }
        let mut partes = malha::juntar_por_material(partes);
        for p in &mut partes {
            if p.tangentes.is_empty() {
                let canal = p
                    .material
                    .map_or(0, |m| materiais[m as usize].canais_uv.normal);
                malha::gerar_tangentes(p, canal);
            }
        }
        Ok(partes)
    }

    /// As quatro juntas mais fortes de cada vértice, com pesos somando 1.
    fn pesos(
        &mut self,
        atributos: &BTreeMap<String, usize>,
        n: usize,
        ordem: &[u16],
        nome: &str,
    ) -> Result<(Vec<[u16; 4]>, Vec<Vec4>), ImportError> {
        let mut conjuntos = Vec::new();
        for k in 0..4 {
            let (Some(j), Some(w)) = (
                atributos.get(&format!("JOINTS_{k}")),
                atributos.get(&format!("WEIGHTS_{k}")),
            ) else {
                break;
            };
            let j = self.doc.inteiros(*j, 4)?;
            let w = self.doc.reais(*w, 4)?;
            if j.len() != n * 4 || w.len() != n * 4 {
                return Err(self.erro(format!("{nome}: juntas ou pesos com tamanho errado")));
            }
            conjuntos.push((j, w));
        }
        if conjuntos.is_empty() {
            self.avisar(format!("{nome}: ligada a um esqueleto, mas sem pesos"));
            return Ok((Vec::new(), Vec::new()));
        }
        let mut juntas = Vec::with_capacity(n);
        let mut pesos = Vec::with_capacity(n);
        let mut cortou = false;
        for v in 0..n {
            let mut todos: Vec<(f32, u16)> = Vec::with_capacity(4);
            for (j, w) in &conjuntos {
                for c in 0..4 {
                    let peso = w[v * 4 + c];
                    if peso <= 0.0 {
                        continue;
                    }
                    let junta = ordem.get(j[v * 4 + c] as usize).ok_or_else(|| {
                        self.erro(format!("{nome}: vértice com junta inexistente"))
                    })?;
                    todos.push((peso, *junta));
                }
            }
            todos.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
            cortou |= todos.len() > 4;
            todos.truncate(4);
            let soma: f32 = todos.iter().map(|t| t.0).sum();
            let (mut js, mut ws) = ([0u16; 4], [0f32; 4]);
            if soma > 0.0 && soma.is_finite() {
                for (c, (w, j)) in todos.iter().enumerate() {
                    js[c] = *j;
                    ws[c] = w / soma;
                }
            } else {
                ws[0] = 1.0;
            }
            juntas.push(js);
            pesos.push(Vec4::from_array(ws));
        }
        if cortou {
            self.avisar(format!(
                "{nome}: vértices com mais de quatro juntas, ficaram as quatro mais fortes"
            ));
        }
        Ok((juntas, pesos))
    }

    // ---- materiais e texturas ----

    fn materiais(&mut self) -> Result<Vec<MaterialVisual>, ImportError> {
        let lista = self.doc.json.materials.clone();
        lista
            .iter()
            .enumerate()
            .map(|(i, m)| self.material(i, m))
            .collect()
    }

    fn material(&mut self, i: usize, m: &MaterialJson) -> Result<MaterialVisual, ImportError> {
        let mut fontes: Vec<FonteUv> = Vec::new();
        let mut uso = |eu: &mut Self,
                       u: &Option<UsoTextura>,
                       srgb: bool|
         -> Result<(Option<u32>, u8), ImportError> {
            let Some(u) = u else { return Ok((None, 0)) };
            let t = eu.pedir_textura(u.index, srgb)?;
            let f = FonteUv::do_uso(u);
            let c = fontes.iter().position(|x| *x == f).unwrap_or_else(|| {
                fontes.push(f);
                fontes.len() - 1
            });
            Ok((Some(t), c as u8))
        };
        let pbr = &m.pbr_metallic_roughness;
        let mut cor = pbr.base_color_factor.unwrap_or([1.0; 4]);
        let mut metalico = pbr.metallic_factor.unwrap_or(1.0);
        let mut rugosidade = pbr.roughness_factor.unwrap_or(1.0);
        let mut uso_cor = pbr.base_color_texture.clone();
        if let Some(e) =
            extensao::<EspecularJson>(&m.extensions, "KHR_materials_pbrSpecularGlossiness")
        {
            cor = e.diffuse_factor.unwrap_or([1.0; 4]);
            uso_cor = e.diffuse_texture;
            metalico = 0.0;
            rugosidade = 1.0 - e.glossiness_factor.unwrap_or(1.0);
            if e.specular_glossiness_texture.is_some() {
                self.avisar(
                    "material especular/brilho antigo: o mapa de brilho foi trocado pelo fator",
                );
            }
        }
        // a cor vem primeiro para ficar com o canal 0
        let (tex_cor, c_cor) = uso(self, &uso_cor, true)?;
        let (tex_metal_rug, c_mr) = uso(self, &pbr.metallic_roughness_texture, false)?;
        let (tex_normal, c_normal) = uso(self, &m.normal_texture, false)?;
        let (tex_oclusao, c_oclusao) = uso(self, &m.occlusion_texture, false)?;
        let (tex_emissivo, c_emissivo) = uso(self, &m.emissive_texture, true)?;
        let forca = m
            .extensions
            .get("KHR_materials_emissive_strength")
            .and_then(|e| e.get("emissiveStrength"))
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(1.0) as f32;
        let nome = m.name.clone().unwrap_or_else(|| format!("material_{i}"));
        for e in m.extensions.keys() {
            if !matches!(
                e.as_str(),
                "KHR_materials_unlit"
                    | "KHR_materials_emissive_strength"
                    | "KHR_materials_pbrSpecularGlossiness"
            ) {
                self.avisar(format!("{nome}: efeito {e} não é usado pela engine"));
            }
        }
        let alfa = match m.alpha_mode.as_deref() {
            Some("MASK") => ModoAlfa::Recorte,
            Some("BLEND") => ModoAlfa::Mistura,
            _ => ModoAlfa::Opaco,
        };
        self.fontes.push(fontes);
        Ok(MaterialVisual {
            nome,
            cor_base: Vec4::from_array(cor),
            metalico: metalico.clamp(0.0, 1.0),
            rugosidade: rugosidade.clamp(0.0, 1.0),
            emissivo: Vec3::from_array(m.emissive_factor.unwrap_or([0.0; 3])) * forca,
            forca_normal: m
                .normal_texture
                .as_ref()
                .and_then(|t| t.scale)
                .unwrap_or(1.0),
            forca_oclusao: m
                .occlusion_texture
                .as_ref()
                .and_then(|t| t.strength)
                .unwrap_or(1.0),
            tex_cor,
            tex_metal_rug,
            tex_normal,
            tex_oclusao,
            tex_emissivo,
            alfa,
            limiar_alfa: m.alpha_cutoff.unwrap_or(0.5),
            // o padrão do glTF é um lado só, e quase nenhum arquivo marca o contrário: a engine decide
            // pela malha
            dois_lados: if m.double_sided {
                visual::Lados::Sim
            } else {
                visual::Lados::Automatico
            },
            sem_luz: m.extensions.contains_key("KHR_materials_unlit"),
            canais_uv: CanaisUv {
                cor: c_cor,
                metal_rug: c_mr,
                normal: c_normal,
                oclusao: c_oclusao,
                emissivo: c_emissivo,
            },
        })
    }

    fn pedir_textura(&mut self, i: usize, srgb: bool) -> Result<u32, ImportError> {
        let t = self
            .doc
            .json
            .textures
            .get(i)
            .cloned()
            .ok_or_else(|| self.erro(format!("textura {i} não existe")))?;
        let Some(imagem) = t.source else {
            let motivo = t.extensions.keys().next().cloned().unwrap_or_default();
            return Err(self.erro(format!(
                "textura {i} só existe em formato não suportado ({motivo}): exporte em PNG ou JPEG"
            )));
        };
        if imagem >= self.doc.json.images.len() {
            return Err(self.erro(format!("textura {i}: imagem inexistente")));
        }
        let a = t
            .sampler
            .and_then(|s| self.doc.json.samplers.get(s).cloned())
            .unwrap_or_default();
        let (s, v) = (a.wrap_s.unwrap_or(10_497), a.wrap_t.unwrap_or(10_497));
        if s != v {
            self.avisar(
                "textura com repetição diferente na horizontal e na vertical: vale a horizontal",
            );
        }
        let p = PedidoTextura {
            imagem,
            srgb,
            repetir: s != 33_071,
            espelhar: s == 33_648,
            pixelada: a.mag_filter == Some(9728),
        };
        let i = self
            .pedidos
            .iter()
            .position(|x| *x == p)
            .unwrap_or_else(|| {
                self.pedidos.push(p);
                self.pedidos.len() - 1
            });
        Ok(i as u32)
    }

    /// Nome e bytes de uma imagem, embutida ou externa.
    fn imagem(&self, i: usize) -> Result<(String, Cow<'_, [u8]>), ImportError> {
        let j = &self.doc.json.images[i];
        let nome = j
            .name
            .clone()
            .filter(|n| !n.is_empty())
            .or_else(|| j.uri.clone().filter(|u| !u.starts_with("data:")))
            .unwrap_or_else(|| format!("imagem_{i}"));
        let bytes = match (&j.uri, j.buffer_view) {
            (Some(u), _) => Cow::Owned(self.doc.ler_uri(u)?),
            (None, Some(v)) => Cow::Borrowed(self.doc.vista(v)?),
            (None, None) => return Err(self.erro(format!("imagem {nome} sem dados"))),
        };
        Ok((nome, bytes))
    }

    fn texturas(&self) -> Result<Vec<Textura>, ImportError> {
        // bytes de cada imagem usada, uma vez só
        let mut imagens: BTreeMap<usize, (String, Cow<'_, [u8]>)> = BTreeMap::new();
        let mut pixels = 0u64;
        for p in &self.pedidos {
            let entrada = match imagens.entry(p.imagem) {
                Entry::Occupied(e) => e.into_mut(),
                Entry::Vacant(e) => e.insert(self.imagem(p.imagem)?),
            };
            let (nome, bytes) = &*entrada;
            let (l, a) =
                textura::dimensoes(bytes).map_err(|e| self.erro(format!("imagem {nome}: {e}")))?;
            pixels += u64::from(l) * u64::from(a);
            if pixels > limites::PIXELS {
                return Err(self.erro("texturas grandes demais no total"));
            }
        }
        self.pedidos
            .par_iter()
            .map(|p| {
                let (nome, bytes) = &imagens[&p.imagem];
                textura::decodificar(bytes, nome, p.srgb)
                    .map(|t| Textura {
                        repetir: p.repetir,
                        espelhar: p.espelhar,
                        pixelada: p.pixelada,
                        ..t
                    })
                    .map_err(|e| self.erro(format!("imagem {nome}: {e}")))
            })
            .collect()
    }

    // ---- animação ----

    fn clipes(&mut self, novo_no: &[Option<usize>]) -> Result<Vec<Clipe>, ImportError> {
        let lista = self.doc.json.animations.clone();
        let mut usados = BTreeMap::new();
        let mut out = Vec::new();
        for (i, a) in lista.iter().enumerate() {
            let bruto = a.name.clone().unwrap_or_else(|| format!("clipe_{i}"));
            // o Blender e outros gravam `Armacao|andar`
            let nome = bruto.rsplit('|').next().unwrap_or(&bruto).to_string();
            let nome = dedup_nome(nome, &mut usados);
            let clipe = self.clipe(nome, a, novo_no)?;
            if !clipe.canais.is_empty() {
                out.push(clipe);
            }
        }
        Ok(out)
    }

    fn clipe(
        &mut self,
        nome: String,
        a: &AnimacaoJson,
        novo_no: &[Option<usize>],
    ) -> Result<Clipe, ImportError> {
        let mut canais = Vec::new();
        let mut duracao = 0f32;
        for c in &a.channels {
            let Some(alvo) = c.target.node else { continue };
            let no = match novo_no.get(alvo) {
                Some(Some(n)) => *n as u32,
                Some(None) => continue,
                None => return Err(self.erro(format!("clipe {nome}: nó inexistente"))),
            };
            let curva = a
                .samplers
                .get(c.sampler)
                .ok_or_else(|| self.erro(format!("clipe {nome}: curva inexistente")))?;
            let n = match c.target.path.as_str() {
                "translation" | "scale" => 3,
                "rotation" => 4,
                "weights" => {
                    let formas = self.doc.json.nodes[alvo]
                        .mesh
                        .and_then(|m| self.doc.json.meshes.get(m))
                        .map_or(0, Self::quantas_formas);
                    if formas == 0 {
                        continue;
                    }
                    formas
                }
                _ => {
                    self.avisar(format!(
                        "clipe {nome}: canal {} não é importado",
                        c.target.path
                    ));
                    continue;
                }
            };
            let mut tempos = self.doc.reais(curva.input, 1)?;
            if tempos.is_empty() {
                continue;
            }
            if tempos.windows(2).any(|w| w[0] > w[1]) || tempos[0] < 0.0 {
                return Err(self.erro(format!("clipe {nome}: instantes fora de ordem")));
            }
            let largura = if c.target.path == "weights" { 1 } else { n };
            let mut valores = self.doc.reais(curva.output, largura)?;
            let modo = curva.interpolation.as_deref().unwrap_or("LINEAR");
            let por_chave = if modo == "CUBICSPLINE" { 3 } else { 1 };
            if valores.len() != tempos.len() * n * por_chave {
                return Err(self.erro(format!("clipe {nome}: curva com tamanho errado")));
            }
            if modo == "CUBICSPLINE" {
                (tempos, valores) = reamostrar(&tempos, &valores, n);
            }
            self.chaves += valores.len();
            if self.chaves > limites::CHAVES {
                return Err(self.erro("animação grande demais"));
            }
            duracao = duracao.max(tempos.last().copied().unwrap_or(0.0));
            canais.push(Canal {
                no,
                interpolacao: if modo == "STEP" {
                    Interpolacao::Degrau
                } else {
                    Interpolacao::Linear
                },
                tempos,
                valores: match c.target.path.as_str() {
                    "translation" => Valores::Translacao(vetores3(&valores)),
                    "scale" => Valores::Escala(vetores3(&valores)),
                    "weights" => Valores::Pesos {
                        formas: n as u32,
                        valores,
                    },
                    _ => Valores::Rotacao(
                        valores
                            .as_chunks::<4>()
                            .0
                            .iter()
                            .map(|q| normalizar(Quat::from_array(*q)))
                            .collect(),
                    ),
                },
            });
        }
        Ok(Clipe {
            nome,
            duracao,
            canais,
        })
    }
}

/// Partes de um nível pronto com as formas na ordem da malha principal, casadas pelo nome.
fn casar_formas(nivel: &Lida, principais: &[FormaExpressao]) -> Vec<Parte> {
    let ordem: Vec<Option<usize>> = principais
        .iter()
        .map(|f| {
            nivel
                .formas
                .iter()
                .position(|x| x.nome.eq_ignore_ascii_case(&f.nome))
        })
        .collect();
    nivel
        .partes
        .iter()
        .map(|p| Parte {
            formas: ordem
                .iter()
                .map(|i| i.and_then(|i| p.formas.get(i)).cloned().unwrap_or_default())
                .collect(),
            ..p.clone()
        })
        .collect()
}

/// Curva cúbica do glTF (tangente de entrada, valor, tangente de saída) → chaves lineares a 60 Hz.
fn reamostrar(tempos: &[f32], valores: &[f32], n: usize) -> (Vec<f32>, Vec<f32>) {
    let pedaco = |k: usize, parte: usize| {
        let i = (k * 3 + parte) * n;
        &valores[i..i + n]
    };
    let (mut t_out, mut v_out) = (vec![tempos[0]], pedaco(0, 1).to_vec());
    for k in 0..tempos.len() - 1 {
        let (t0, dt) = (tempos[k], tempos[k + 1] - tempos[k]);
        let passos = (dt * 60.0).ceil().clamp(1.0, 240.0) as usize;
        let (p0, m0) = (pedaco(k, 1), pedaco(k, 2));
        let (m1, p1) = (pedaco(k + 1, 0), pedaco(k + 1, 1));
        for s in 1..=passos {
            let u = s as f32 / passos as f32;
            let (u2, u3) = (u * u, u * u * u);
            t_out.push(if s == passos {
                tempos[k + 1]
            } else {
                t0 + dt * u
            });
            for c in 0..n {
                v_out.push(
                    (2.0 * u3 - 3.0 * u2 + 1.0) * p0[c]
                        + (u3 - 2.0 * u2 + u) * dt * m0[c]
                        + (3.0 * u2 - 2.0 * u3) * p1[c]
                        + (u3 - u2) * dt * m1[c],
                );
            }
        }
    }
    (t_out, v_out)
}

/// Triângulos de cada modo de desenho.
fn triangular(modo: u32, i: &[u32]) -> Option<Vec<u32>> {
    let mut v = match modo {
        4 => i[..i.len() / 3 * 3].to_vec(),
        5 => i
            .windows(3)
            .enumerate()
            .flat_map(|(k, t)| {
                if k % 2 == 0 {
                    [t[0], t[1], t[2]]
                } else {
                    [t[1], t[0], t[2]]
                }
            })
            .collect(),
        6 => i
            .get(1..)
            .unwrap_or_default()
            .windows(2)
            .flat_map(|t| [i[0], t[0], t[1]])
            .collect(),
        _ => return None,
    };
    // triângulo com vértice repetido não tem área
    let mut k = 0;
    for t in 0..v.len() / 3 {
        let [a, b, c] = [v[t * 3], v[t * 3 + 1], v[t * 3 + 2]];
        if a != b && b != c && a != c {
            v[k..k + 3].copy_from_slice(&[a, b, c]);
            k += 3;
        }
    }
    v.truncate(k);
    Some(v)
}

fn vetores3(v: &[f32]) -> Vec<Vec3> {
    v.as_chunks::<3>()
        .0
        .iter()
        .map(|x| Vec3::from_array(*x))
        .collect()
}

fn vetores4(v: &[f32]) -> Vec<Vec4> {
    v.as_chunks::<4>()
        .0
        .iter()
        .map(|x| Vec4::from_array(*x))
        .collect()
}

fn normalizar(q: Quat) -> Quat {
    let l = q.length_squared();
    if l.is_finite() && l > 1e-12 {
        q.normalize()
    } else {
        Quat::IDENTITY
    }
}

/// Decompõe uma matriz, com reserva para as degeneradas.
fn de_matriz(m: &Mat4) -> Transform {
    let det = m.determinant();
    if det.is_finite() && det.abs() > 1e-20 {
        let (s, r, t) = m.to_scale_rotation_translation();
        return Transform {
            translation: t,
            rotation: normalizar(r),
            scale: s,
        };
    }
    Transform {
        translation: m.w_axis.truncate(),
        rotation: Quat::IDENTITY,
        scale: Vec3::new(m.x_axis.length(), m.y_axis.length(), m.z_axis.length()),
    }
}

fn nome_exibicao(caminho: &str) -> String {
    Path::new(caminho)
        .file_stem()
        .map_or_else(|| caminho.to_string(), |s| s.to_string_lossy().into_owned())
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn tiras_e_leques() {
        assert_eq!(
            triangular(5, &[0, 1, 2, 3]).unwrap(),
            vec![0, 1, 2, 2, 1, 3]
        );
        assert_eq!(
            triangular(6, &[0, 1, 2, 3]).unwrap(),
            vec![0, 1, 2, 0, 2, 3]
        );
        assert_eq!(triangular(6, &[]).unwrap(), Vec::<u32>::new());
        assert_eq!(triangular(4, &[0, 0, 1, 0, 1]).unwrap(), Vec::<u32>::new());
    }

    #[test]
    fn cubica_passa_pelas_chaves_e_curva_no_meio() {
        // valor 0 → 1 com tangentes nulas: suavização clássica
        let v = [0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
        let (t, x) = reamostrar(&[0.0, 1.0], &v, 1);
        assert_eq!(t.len(), 61);
        assert_eq!((x[0], x[60]), (0.0, 1.0));
        assert!((x[30] - 0.5).abs() < 1e-5);
        assert!((x[15] - 0.156_25).abs() < 1e-4);
    }

    #[test]
    fn transformacao_de_uv_na_ordem_do_gltf() {
        let f = FonteUv {
            conjunto: 0,
            deslocamento: Vec2::new(0.25, 0.0),
            escala: Vec2::new(2.0, 1.0),
            rotacao: std::f32::consts::FRAC_PI_2,
        };
        // escala (2,1) → (2,0); rotação de 90° → (0,-2); deslocamento → (0,25,-2)
        assert!(f.aplicar(Vec2::X).abs_diff_eq(Vec2::new(0.25, -2.0), 1e-5));
    }

    #[test]
    fn nomes_de_lod() {
        assert_eq!(nome_lod("Casa_LOD2"), Some(("Casa", 2)));
        assert_eq!(nome_lod("Casa_lodx"), None);
        assert_eq!(nome_lod("Casa"), None);
    }
}
