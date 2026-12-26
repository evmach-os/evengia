//! Acabamento das malhas: soldar vértices, normais, tangentes, superfície fechada, limites e níveis
//! de detalhe.

use super::casca;
use glam::{Mat4, Vec2, Vec3, Vec4};
use sim_core::Aabb;
use std::collections::{BTreeMap, HashMap};
use visual::{DeltaForma, FormaExpressao, Malha, Modelo, NivelMalha, Parte};

/// Ângulo a partir do qual uma aresta sem normais fica viva.
const COS_ARESTA_VIVA: f32 = 0.707;
/// Faces por vértice acima das quais a normal vira a média simples (evita custo quadrático).
const VALENCIA_MAX: usize = 64;
/// Abaixo disto não vale a pena ter níveis.
const TRIANGULOS_MIN: usize = 600;
/// (fração dos triângulos, erro relativo ao tamanho da malha) de cada nível gerado.
const NIVEIS: [(f32, f32); 3] = [(0.5, 0.01), (0.22, 0.03), (0.08, 0.08)];
/// `tela_min` por posição; o último nível sempre serve.
const TELA: [f32; 8] = [0.35, 0.15, 0.06, 0.03, 0.015, 0.008, 0.004, 0.002];

fn bits(v: Vec3) -> [u32; 3] {
    // +0 e -0 são a mesma posição
    (v + Vec3::ZERO).to_array().map(f32::to_bits)
}

/// Rótulo por posição: vértices no mesmo ponto recebem o mesmo número.
fn soldar_posicoes(posicoes: &[Vec3], mapa: &mut HashMap<[u32; 3], u32>) -> Vec<u32> {
    // o mapa só é consultado; a numeração vem da ordem dos vértices
    posicoes
        .iter()
        .map(|p| {
            let n = mapa.len() as u32;
            *mapa.entry(bits(*p)).or_insert(n)
        })
        .collect()
}

/// Copia para `out` o vértice `i` de `p`.
fn copiar_vertice(p: &Parte, i: usize, out: &mut Parte) {
    fn um<T: Copy>(de: &[T], i: usize, para: &mut Vec<T>) {
        if let Some(x) = de.get(i) {
            para.push(*x);
        }
    }
    um(&p.posicoes, i, &mut out.posicoes);
    um(&p.normais, i, &mut out.normais);
    um(&p.tangentes, i, &mut out.tangentes);
    um(&p.uvs, i, &mut out.uvs);
    for (de, para) in p.uvs_extras.iter().zip(&mut out.uvs_extras) {
        um(de, i, para);
    }
    um(&p.cores, i, &mut out.cores);
    um(&p.juntas, i, &mut out.juntas);
    um(&p.pesos, i, &mut out.pesos);
}

fn vazia_como(p: &Parte) -> Parte {
    Parte {
        material: p.material,
        uvs_extras: vec![Vec::new(); p.uvs_extras.len()],
        ..Parte::default()
    }
}

/// Leva as formas para uma parte refeita; `origem[novo]` = vértice de `p`.
fn levar_formas(p: &Parte, out: &mut Parte, origem: &[u32]) {
    let mut lugar = vec![
        u32::MAX;
        if p.formas.is_empty() {
            0
        } else {
            p.posicoes.len()
        }
    ];
    out.formas = p
        .formas
        .iter()
        .map(|f| {
            for (k, v) in f.vertices.iter().enumerate() {
                lugar[*v as usize] = k as u32;
            }
            let mut d = DeltaForma::default();
            for (novo, velho) in origem.iter().enumerate() {
                let k = lugar[*velho as usize];
                if k == u32::MAX {
                    continue;
                }
                let k = k as usize;
                d.vertices.push(novo as u32);
                d.posicoes.push(f.posicoes[k]);
                d.normais.extend(f.normais.get(k));
                d.tangentes.extend(f.tangentes.get(k));
            }
            for v in &f.vertices {
                lugar[*v as usize] = u32::MAX;
            }
            d
        })
        .collect();
}

/// Nova parte só com os vértices citados por `indices`, na ordem do primeiro uso.
fn compactar(p: &Parte, indices: &[u32]) -> Parte {
    let mut novo = vec![u32::MAX; p.posicoes.len()];
    let mut out = vazia_como(p);
    let mut origem = Vec::new();
    for i in indices {
        let n = &mut novo[*i as usize];
        if *n == u32::MAX {
            *n = out.posicoes.len() as u32;
            origem.push(*i);
            copiar_vertice(p, *i as usize, &mut out);
        }
        out.indices.push(*n);
    }
    levar_formas(p, &mut out, &origem);
    out
}

/// Um vértice por canto de triângulo.
fn abrir_cantos(p: &Parte) -> Parte {
    let mut out = vazia_como(p);
    for i in &p.indices {
        copiar_vertice(p, *i as usize, &mut out);
    }
    out.indices = (0..p.indices.len() as u32).collect();
    levar_formas(p, &mut out, &p.indices);
    out
}

/// Junta vértices idênticos em todos os atributos. `origem` é o vértice de que cada um foi aberto: com
/// formas de expressão, só se juntam os do mesmo, porque iguais em repouso podem se mexer diferente.
fn soldar(p: &Parte, origem: &[u32]) -> Parte {
    let mut chaves: Vec<u32> = Vec::new();
    let n = p.posicoes.len();
    for (i, velho) in origem.iter().enumerate() {
        chaves.extend(p.posicoes[i].to_array().map(f32::to_bits));
        if let Some(v) = p.normais.get(i) {
            chaves.extend(v.to_array().map(f32::to_bits));
        }
        if let Some(v) = p.tangentes.get(i) {
            chaves.extend(v.to_array().map(f32::to_bits));
        }
        for v in std::iter::once(&p.uvs)
            .chain(&p.uvs_extras)
            .filter_map(|u| u.get(i))
        {
            chaves.extend(v.to_array().map(f32::to_bits));
        }
        if let Some(v) = p.cores.get(i) {
            chaves.extend(v.to_array().map(f32::to_bits));
        }
        if let Some(v) = p.juntas.get(i) {
            chaves.extend(v.map(u32::from));
        }
        if let Some(v) = p.pesos.get(i) {
            chaves.extend(v.to_array().map(f32::to_bits));
        }
        if !p.formas.is_empty() {
            chaves.push(*velho);
        }
    }
    if n == 0 {
        return p.clone();
    }
    let passo = chaves.len() / n;
    let mut vistos: HashMap<&[u32], u32> = HashMap::with_capacity(n);
    let mut out = vazia_como(p);
    let mut novo = Vec::with_capacity(n);
    let mut de = Vec::new();
    for (i, chave) in chaves.chunks_exact(passo).enumerate() {
        let proximo = out.posicoes.len() as u32;
        let id = *vistos.entry(chave).or_insert(proximo);
        if id == proximo {
            de.push(i as u32);
            copiar_vertice(p, i, &mut out);
        }
        novo.push(id);
    }
    out.indices = p.indices.iter().map(|i| novo[*i as usize]).collect();
    levar_formas(p, &mut out, &de);
    out
}

fn triangulos(p: &Parte) -> impl Iterator<Item = [u32; 3]> + '_ {
    p.indices.as_chunks::<3>().0.iter().copied()
}

/// Normal com comprimento = duas vezes a área.
fn normal_area(p: &Parte, t: [u32; 3]) -> Vec3 {
    let [a, b, c] = t.map(|i| p.posicoes[i as usize]);
    let n = (b - a).cross(c - a);
    if n.is_finite() { n } else { Vec3::ZERO }
}

/// Calcula normais: suaves nas superfícies curvas, vivas nas quinas.
pub(super) fn gerar_normais(p: &mut Parte) {
    p.normais.clear();
    let faces: Vec<Vec3> = triangulos(p).map(|t| normal_area(p, t)).collect();
    let rotulos = soldar_posicoes(&p.posicoes, &mut HashMap::new());
    let grupos = rotulos.iter().max().map_or(0, |m| *m as usize + 1);
    let mut por_vertice: Vec<Vec<u32>> = vec![Vec::new(); grupos];
    for (f, t) in triangulos(p).enumerate() {
        for i in t {
            por_vertice[rotulos[i as usize] as usize].push(f as u32);
        }
    }
    let medias: Vec<Vec3> = por_vertice
        .iter()
        .map(|v| v.iter().map(|f| faces[*f as usize]).sum::<Vec3>())
        .collect();
    let mut aberta = abrir_cantos(p);
    aberta.normais = p
        .indices
        .iter()
        .enumerate()
        .map(|(canto, i)| {
            let r = rotulos[*i as usize] as usize;
            let minha = faces[canto / 3];
            let dir = minha.normalize_or_zero();
            let soma = if por_vertice[r].len() > VALENCIA_MAX || dir == Vec3::ZERO {
                medias[r]
            } else {
                por_vertice[r]
                    .iter()
                    .map(|f| faces[*f as usize])
                    .filter(|n| n.normalize_or_zero().dot(dir) >= COS_ARESTA_VIVA)
                    .sum()
            };
            soma.normalize_or(dir).normalize_or(Vec3::Y)
        })
        .collect();
    *p = soldar(&aberta, &p.indices);
}

/// Mudança das normais das formas que o arquivo trouxe só com posições: compara as normais suaves da
/// malha em repouso e deformada, e guarda a diferença.
pub(super) fn completar_normais_das_formas(p: &mut Parte) {
    if p.formas
        .iter()
        .all(|f| f.vertices.is_empty() || !f.normais.is_empty())
    {
        return;
    }
    let rotulos = soldar_posicoes(&p.posicoes, &mut HashMap::new());
    let grupos = rotulos.iter().max().map_or(0, |m| *m as usize + 1);
    let mut faces_do_grupo: Vec<Vec<u32>> = vec![Vec::new(); grupos];
    let tris: Vec<[u32; 3]> = triangulos(p).collect();
    for (f, t) in tris.iter().enumerate() {
        for i in t {
            faces_do_grupo[rotulos[*i as usize] as usize].push(f as u32);
        }
    }
    let base: Vec<Vec3> = tris.iter().map(|t| normal_area(p, *t)).collect();
    let mut antes = vec![Vec3::ZERO; grupos];
    for (soma, faces) in antes.iter_mut().zip(&faces_do_grupo) {
        *soma = faces.iter().map(|f| base[*f as usize]).sum();
    }
    let mut formas = std::mem::take(&mut p.formas);
    let mut desloca = vec![Vec3::ZERO; p.posicoes.len()];
    for f in formas.iter_mut().filter(|f| f.normais.is_empty()) {
        for (v, d) in f.vertices.iter().zip(&f.posicoes) {
            desloca[*v as usize] = *d;
        }
        // só as faces e os grupos tocados pela forma
        let mut faces: Vec<u32> = f
            .vertices
            .iter()
            .flat_map(|v| &faces_do_grupo[rotulos[*v as usize] as usize])
            .copied()
            .collect();
        faces.sort_unstable();
        faces.dedup();
        let mut troca: BTreeMap<u32, Vec3> = BTreeMap::new();
        for i in &faces {
            let t = tris[*i as usize];
            let [a, b, c] = t.map(|v| p.posicoes[v as usize] + desloca[v as usize]);
            let n = (b - a).cross(c - a);
            let n = if n.is_finite() { n } else { Vec3::ZERO };
            for v in t {
                *troca.entry(rotulos[v as usize]).or_insert(Vec3::ZERO) += n - base[*i as usize];
            }
        }
        let mut novo: BTreeMap<u32, (Vec3, Vec3)> = f
            .vertices
            .iter()
            .map(|v| (*v, (desloca[*v as usize], Vec3::ZERO)))
            .collect();
        for v in faces.iter().flat_map(|i| tris[*i as usize]) {
            let g = rotulos[v as usize];
            let velha = antes[g as usize].normalize_or_zero();
            let nova = (antes[g as usize] + troca[&g]).normalize_or(velha);
            novo.entry(v).or_insert((desloca[v as usize], Vec3::ZERO)).1 = nova - velha;
        }
        for v in &f.vertices {
            desloca[*v as usize] = Vec3::ZERO;
        }
        f.tangentes.clear();
        f.vertices = novo.keys().copied().collect();
        f.posicoes = novo.values().map(|x| x.0).collect();
        f.normais = novo.values().map(|x| x.1).collect();
    }
    p.formas = formas;
}

struct Cantos<'a> {
    parte: &'a Parte,
    uvs: &'a [Vec2],
    /// Triângulos com três pontos diferentes: com os outros, a biblioteca se perde nos índices.
    faces: Vec<usize>,
    saida: Vec<Vec4>,
}

impl Cantos<'_> {
    fn canto(&self, face: usize, vert: usize) -> usize {
        self.faces[face] * 3 + vert
    }

    fn indice(&self, face: usize, vert: usize) -> usize {
        self.parte.indices[self.canto(face, vert)] as usize
    }
}

impl mikktspace::Geometry for Cantos<'_> {
    fn num_faces(&self) -> usize {
        self.faces.len()
    }
    fn num_vertices_of_face(&self, _face: usize) -> usize {
        3
    }
    fn position(&self, face: usize, vert: usize) -> [f32; 3] {
        self.parte.posicoes[self.indice(face, vert)].to_array()
    }
    fn normal(&self, face: usize, vert: usize) -> [f32; 3] {
        self.parte.normais[self.indice(face, vert)].to_array()
    }
    fn tex_coord(&self, face: usize, vert: usize) -> [f32; 2] {
        self.uvs[self.indice(face, vert)].to_array()
    }
    fn set_tangent_encoded(&mut self, t: [f32; 4], face: usize, vert: usize) {
        let k = self.canto(face, vert);
        self.saida[k] = Vec4::from_array(t);
    }
}

/// Gera tangentes (mikktspace) para o canal de UV da normal. Sem UV não há tangente.
pub(super) fn gerar_tangentes(p: &mut Parte, canal: u8) {
    p.tangentes.clear();
    let uvs = p.canal_uv(canal).to_vec();
    if uvs.is_empty() || p.indices.is_empty() {
        return;
    }
    let faces = p
        .indices
        .as_chunks::<3>()
        .0
        .iter()
        .enumerate()
        .filter(|(_, t)| {
            let [a, b, c] = t.map(|i| p.posicoes[i as usize]);
            a != b && b != c && a != c
        })
        .map(|(k, _)| k)
        .collect();
    let mut c = Cantos {
        parte: p,
        uvs: &uvs,
        faces,
        saida: vec![Vec4::ZERO; p.indices.len()],
    };
    if !c.faces.is_empty() {
        // a biblioteca é tradução do C e supõe malha comportada: numa falha, vale a tangente de reserva
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            mikktspace::generate_tangents(&mut c)
        }));
    }
    let cantos = c.saida;
    let mut aberta = abrir_cantos(p);
    aberta.tangentes = cantos
        .iter()
        .zip(&aberta.normais)
        .map(|(t, n)| {
            let sinal = if t.w < 0.0 { -1.0 } else { 1.0 };
            let v = t.truncate();
            let boa = v.is_finite() && v.length_squared() > 1e-12;
            let v = if boa {
                v.normalize()
            } else {
                n.any_orthonormal_vector()
            };
            v.extend(sinal)
        })
        .collect();
    *p = soldar(&aberta, &p.indices);
}

fn limites(partes: &[Parte]) -> Aabb {
    let mut l = Aabb::EMPTY;
    for v in partes.iter().flat_map(|p| &p.posicoes) {
        l.grow(*v);
    }
    l
}

fn contar(partes: &[Parte]) -> usize {
    partes.iter().map(|p| p.indices.len() / 3).sum()
}

fn simplificar(p: &Parte, fracao: f32, erro: f32, travar_borda: bool) -> Option<Parte> {
    let alvo = ((p.indices.len() / 3) as f32 * fracao).ceil() as usize * 3;
    let dados: &[u8] = bytemuck::cast_slice(&p.posicoes);
    let v = meshopt::VertexDataAdapter::new(dados, size_of::<Vec3>(), 0).ok()?;
    // normais e UV pesam no erro, para não borrar textura nem sombreado
    let com_uv = !p.uvs.is_empty();
    let mut atributos = Vec::with_capacity(p.posicoes.len() * 5);
    for i in 0..p.posicoes.len() {
        atributos.extend(p.normais[i].to_array());
        atributos.extend(p.uvs.get(i).copied().unwrap_or(Vec2::ZERO).to_array());
    }
    let pesos = if com_uv {
        [0.5, 0.5, 0.5, 0.5, 0.5]
    } else {
        [0.5, 0.5, 0.5, 0.0, 0.0]
    };
    // rosto e outras áreas que se mexem perdem triângulos por último
    let mut travas = vec![meshopt::SimplifyVertex::None; p.posicoes.len()];
    for v in p.formas.iter().flat_map(|f| {
        f.vertices
            .iter()
            .zip(&f.posicoes)
            .filter(|(_, d)| d.length_squared() > 1e-12)
            .map(|(v, _)| v)
    }) {
        travas[*v as usize] = meshopt::SimplifyVertex::Priority;
    }
    let opcoes = if travar_borda {
        meshopt::SimplifyOptions::LockBorder
    } else {
        meshopt::SimplifyOptions::None
    };
    let indices = meshopt::simplify_with_attributes_and_locks(
        &p.indices,
        &v,
        &atributos,
        &pesos,
        5 * size_of::<f32>(),
        &travas,
        alvo,
        erro,
        opcoes,
        None,
    );
    if indices.is_empty() {
        return None;
    }
    let indices = meshopt::optimize_vertex_cache(&indices, p.posicoes.len());
    Some(compactar(p, &indices))
}

fn gerar_niveis(base: Vec<Parte>) -> Vec<Vec<Parte>> {
    let total = contar(&base);
    let mut niveis = vec![base];
    if total < TRIANGULOS_MIN {
        return niveis;
    }
    let mut anterior = total;
    for (fracao, erro) in NIVEIS {
        let partes: Vec<Parte> = niveis[0]
            .iter()
            .map(|p| {
                // parte pequena demais some inteira se simplificada: fica como está
                Parte {
                    aberta: p.aberta,
                    ..simplificar(p, fracao, erro, niveis[0].len() > 1).unwrap_or_else(|| p.clone())
                }
            })
            .collect();
        let n = contar(&partes);
        // ganho pequeno não paga outro nível
        if n as f32 > anterior as f32 * 0.85 {
            continue;
        }
        anterior = n;
        niveis.push(partes);
    }
    niveis
}

/// Monta a malha: níveis prontos do artista (`prontos`) ou gerados, limites e marca de fechada.
pub(super) fn montar(
    nome: String,
    partes: Vec<Parte>,
    mut formas: Vec<FormaExpressao>,
    prontos: Option<Vec<Vec<Parte>>>,
) -> (Malha, Vec<String>) {
    let mut partes = partes;
    let feito = casca::conferir(&mut partes);
    let mut avisos = Vec::new();
    if feito.viradas > 0 {
        avisos.push(format!(
            "{nome}: {} peça(s) do avesso, viradas na importação",
            feito.viradas
        ));
    }
    if feito.normais > 0 {
        avisos.push(format!(
            "{nome}: {} peça(s) com as normais contra as faces, acertadas na importação",
            feito.normais
        ));
    }
    let fechada = contar(&partes) > 0 && partes.iter().all(|p| !p.aberta);
    let partes: Vec<Parte> = partes
        .into_iter()
        .map(|p| {
            let i = meshopt::optimize_vertex_cache(&p.indices, p.posicoes.len());
            Parte {
                aberta: p.aberta,
                ..compactar(&p, &i)
            }
        })
        .collect();
    let limites = limites(&partes);
    for (i, f) in formas.iter_mut().enumerate() {
        f.alcance = partes
            .iter()
            .filter_map(|p| p.formas.get(i))
            .flat_map(|d| &d.posicoes)
            .map(|d| d.length())
            .fold(0.0, f32::max);
    }
    let niveis = match prontos {
        Some(mais) => std::iter::once(partes)
            .chain(mais.into_iter().map(|mut n| {
                casca::conferir(&mut n);
                n
            }))
            .collect(),
        None => gerar_niveis(partes),
    };
    let malha = Malha {
        nome,
        niveis: com_tela(niveis),
        limites,
        fechada,
        formas,
    };
    (malha, avisos)
}

/// Distribui `tela_min`: o último nível vale para qualquer distância.
pub(super) fn com_tela(niveis: Vec<Vec<Parte>>) -> Vec<NivelMalha> {
    let ultimo = niveis.len().saturating_sub(1);
    niveis
        .into_iter()
        .take(TELA.len() + 1)
        .enumerate()
        .map(|(i, partes)| NivelMalha {
            tela_min: if i >= ultimo.min(TELA.len()) {
                0.0
            } else {
                TELA[i]
            },
            partes,
        })
        .collect()
}

/// Junta partes do mesmo material e com os mesmos atributos: menos desenhos.
pub(super) fn juntar_por_material(partes: Vec<Parte>) -> Vec<Parte> {
    let forma = |p: &Parte| {
        (
            p.material,
            p.uvs.is_empty(),
            p.uvs_extras.len(),
            p.cores.is_empty(),
            p.juntas.is_empty(),
        )
    };
    let mut out: Vec<Parte> = Vec::new();
    for p in partes {
        let Some(a) = out.iter_mut().find(|a| forma(a) == forma(&p)) else {
            out.push(p);
            continue;
        };
        let base = a.posicoes.len() as u32;
        // tangentes são refeitas se só um dos lados tiver
        if a.tangentes.is_empty() != p.tangentes.is_empty() {
            a.tangentes.clear();
        } else {
            a.tangentes.extend(p.tangentes);
        }
        a.posicoes.extend(p.posicoes);
        a.normais.extend(p.normais);
        a.uvs.extend(p.uvs);
        for (x, y) in a.uvs_extras.iter_mut().zip(p.uvs_extras) {
            x.extend(y);
        }
        a.cores.extend(p.cores);
        a.juntas.extend(p.juntas);
        a.pesos.extend(p.pesos);
        a.indices.extend(p.indices.iter().map(|i| i + base));
        for (x, y) in a.formas.iter_mut().zip(p.formas) {
            // vetor opcional que só um lado tem é completado com zero
            let (nx, ny) = (x.vertices.len(), y.vertices.len());
            let juntar = |a: &mut Vec<Vec3>, b: Vec<Vec3>| {
                if a.is_empty() && b.is_empty() {
                    return;
                }
                a.resize(nx, Vec3::ZERO);
                a.extend(b);
                a.resize(nx + ny, Vec3::ZERO);
            };
            juntar(&mut x.posicoes, y.posicoes);
            juntar(&mut x.normais, y.normais);
            juntar(&mut x.tangentes, y.tangentes);
            x.vertices.extend(y.vertices.iter().map(|v| v + base));
        }
    }
    out
}

/// Matriz global de cada nó em repouso.
pub(super) fn globais(m: &Modelo) -> Vec<Mat4> {
    let mut g: Vec<Mat4> = Vec::with_capacity(m.nos.len());
    for n in &m.nos {
        let local = Mat4::from_scale_rotation_translation(
            n.local.scale,
            n.local.rotation,
            n.local.translation,
        );
        let pai = n.pai.and_then(|p| g.get(p as usize)).copied();
        g.push(pai.map_or(local, |p| p * local));
    }
    g
}

/// Caixa do modelo inteiro em repouso, com pele aplicada. Colisores só contam quando não há malha visível:
/// uma caixa vazia (infinita ao contrário) estragaria a conta de quem a soma a outras.
pub(super) fn limites_do_modelo(m: &Modelo) -> Aabb {
    let visivel = limites_dos_nos(m, false);
    if visivel.min.cmple(visivel.max).all() {
        visivel
    } else {
        limites_dos_nos(m, true)
    }
}

fn limites_dos_nos(m: &Modelo, colisores: bool) -> Aabb {
    let g = globais(m);
    let mut trabalho = 0usize;
    let mut l = Aabb::EMPTY;
    for (no, global) in m.nos.iter().zip(&g) {
        if no.e_colisor() != colisores {
            continue;
        }
        let Some(malha) = no.malha.and_then(|i| m.malhas.get(i as usize)) else {
            continue;
        };
        let Some(nivel) = malha.niveis.first() else {
            continue;
        };
        let pele: Option<Vec<Mat4>> =
            no.esqueleto
                .and_then(|e| m.esqueletos.get(e as usize))
                .map(|e| {
                    e.juntas
                        .iter()
                        .zip(&e.inversas)
                        .map(|(j, i)| g[*j as usize] * *i)
                        .collect()
                });
        // muitas cópias de uma malha enorme: bastam os cantos da caixa
        trabalho += nivel.partes.iter().map(|p| p.posicoes.len()).sum::<usize>();
        if trabalho > super::limites::VERTICES && pele.is_none() {
            let (a, b) = (malha.limites.min, malha.limites.max);
            for k in 0..8 {
                let canto = Vec3::new(
                    if k & 1 == 0 { a.x } else { b.x },
                    if k & 2 == 0 { a.y } else { b.y },
                    if k & 4 == 0 { a.z } else { b.z },
                );
                l.grow(global.transform_point3(canto));
            }
            continue;
        }
        for p in &nivel.partes {
            for (i, v) in p.posicoes.iter().enumerate() {
                let ponto = match (&pele, p.juntas.get(i), p.pesos.get(i)) {
                    (Some(pele), Some(j), Some(w)) => j
                        .iter()
                        .zip(w.to_array())
                        .filter(|(_, w)| *w > 0.0)
                        .map(|(j, w)| {
                            pele.get(*j as usize).map_or(*v, |m| m.transform_point3(*v)) * w
                        })
                        .sum(),
                    _ => global.transform_point3(*v),
                };
                if ponto.is_finite() {
                    l.grow(ponto);
                }
            }
        }
    }
    l
}
