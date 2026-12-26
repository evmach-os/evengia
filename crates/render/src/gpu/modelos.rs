//! Modelos na GPU: vértices, materiais e texturas preparados fora da thread do quadro, escolha do
//! nível de detalhe e junção de instâncias.

use super::malhas::buffer;
use super::texturas::{
    Amostradores, CacheImagens, ENVIO_POR_QUADRO, ModoAmostra, Niveis, chave, gerar_niveis,
};
use super::types::{MaterialUniform, ModeloVertex, unorm16};
use super::visao::{distancia, tamanho_na_tela};
use crate::hibridos::{MaterialTrocado, ModeloCena, fatia, globais_dos_nos, transformar_caixa};
use crate::pose::CameraPose;
use crate::scene::{Highlight, Juntas, Pose};
use crate::tarefas::Vez;
use crossbeam_channel::{Receiver, unbounded};
use glam::Mat4;
use rayon::prelude::*;
use sim_core::Aabb;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::sync::{Arc, Weak};
use visual::{MaterialVisual, Modelo, ModoAlfa, NivelMalha, Parte, aplicar_formas};

/// Vértices de uma parte no formato da GPU.
fn vertices(p: &Parte, pesos: &[f32]) -> Vec<ModeloVertex> {
    let com_formas = (!p.formas.is_empty()).then(|| aplicar_formas(p, pesos));
    let (posicoes, normais) = match &com_formas {
        Some((a, b)) => (a, b),
        None => (&p.posicoes, &p.normais),
    };
    let uv = |i: usize, canal: u8| p.canal_uv(canal).get(i).map_or([0.0; 2], |u| u.to_array());
    let par = |i: usize, canal: u8| {
        let (a, b) = (uv(i, canal), uv(i, canal + 1));
        [a[0], a[1], b[0], b[1]]
    };
    (0..p.posicoes.len())
        .map(|i| {
            let cor = p.cores.get(i).map_or([1.0; 4], |c| c.to_array());
            ModeloVertex {
                position: posicoes[i].to_array(),
                normal: normais.get(i).map_or([0.0, 1.0, 0.0], |n| n.to_array()),
                tangente: p.tangentes.get(i).map_or([0.0; 4], |t| t.to_array()),
                uv01: par(i, 0),
                uv23: par(i, 2),
                cor: cor.map(unorm16),
                juntas: match (p.juntas.get(i), p.pesos.get(i)) {
                    (Some(j), Some(w)) => Juntas::novas(*j, w.to_array()),
                    _ => Juntas::default(),
                },
                celula: 0,
            }
        })
        .collect()
}

struct PartePronta {
    vertices: Vec<ModeloVertex>,
    indices: Vec<u32>,
    material: u32,
    aberta: bool,
}

/// Modelo convertido na CPU, esperando o envio.
struct Preparo {
    malhas: Vec<Vec<(f32, Vec<PartePronta>)>>,
    texturas: Vec<(Niveis, [u64; 2])>,
}

/// Resumo do conteúdo de uma imagem: igual só para imagens iguais e do mesmo tipo.
fn resumo(t: &visual::Textura) -> [u64; 2] {
    use std::hash::{DefaultHasher, Hash, Hasher};
    [0u8, 1].map(|k| {
        let mut h = DefaultHasher::new();
        (k, t.largura, t.altura, t.srgb).hash(&mut h);
        t.rgba.hash(&mut h);
        h.finish()
    })
}

fn preparar(m: &Modelo, limite: u32) -> Preparo {
    let padrao = m.materiais.len() as u32;
    let nivel = |n: &NivelMalha, pesos: &[f32]| {
        let partes = n
            .partes
            .iter()
            .map(|p| PartePronta {
                vertices: vertices(p, pesos),
                // índice fora da faixa não chega à GPU
                indices: p
                    .indices
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .filter(|t| t.iter().all(|&i| (i as usize) < p.posicoes.len()))
                    .flatten()
                    .copied()
                    .collect(),
                material: p.material.filter(|&k| k < padrao).unwrap_or(padrao),
                aberta: p.aberta,
            })
            .collect();
        (n.tela_min, partes)
    };
    Preparo {
        malhas: m
            .malhas
            .par_iter()
            .map(|m| {
                let pesos: Vec<f32> = m.formas.iter().map(|f| f.peso).collect();
                m.niveis.iter().map(|n| nivel(n, &pesos)).collect()
            })
            .collect(),
        texturas: m
            .texturas
            .par_iter()
            .map(|t| (gerar_niveis(t, limite), resumo(t)))
            .collect(),
    }
}

struct ParteGpu {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    quantos: u32,
    material: u32,
    aberta: bool,
}

struct MaterialGpu {
    uniform: wgpu::Buffer,
    grupo: wgpu::BindGroup,
    modo: u8,
    lados: visual::Lados,
}

struct ModeloGpu {
    malhas: Vec<Vec<(f32, Vec<ParteGpu>)>>,
    /// Um por material do modelo e, no fim, o padrão.
    materiais: Vec<MaterialGpu>,
    texturas: Vec<ImagemNaGpu>,
    /// Matriz de cada nó no repouso.
    repouso: Vec<Mat4>,
}

type ImagemNaGpu = (Arc<wgpu::TextureView>, ModoAmostra);

enum Situacao {
    Preparando(Receiver<Preparo>),
    /// Texturas indo aos poucos.
    Enviando(Box<Preparo>, Vec<ImagemNaGpu>),
    Pronto(Box<ModeloGpu>),
}

/// Texturas de falta: branca, normal reta.
struct Neutras {
    branca: wgpu::TextureView,
    normal: wgpu::TextureView,
}

/// Modelos e materiais trocados na GPU, guardados pelo endereço do `Arc`.
pub(crate) struct CacheModelos {
    modelos: BTreeMap<usize, (Arc<Modelo>, Situacao, u64)>,
    trocas: BTreeMap<usize, (Arc<MaterialTrocado>, MaterialGpu, u64)>,
    expressoes: BTreeMap<ChaveExpressao, Expressao>,
    pub(crate) marcadas: super::marcadas::Marcadas,
    /// Nível em que cada malha de cada personagem está, e o último quadro em que apareceu.
    niveis: BTreeMap<(u64, u32), (usize, u64)>,
    /// Imagens de modelo na GPU, pelo conteúdo: pessoas com a mesma roupa usam a mesma.
    imagens: BTreeMap<[u64; 2], Weak<wgpu::TextureView>>,
    neutras: Neutras,
    quadro: u64,
    /// Modelos pedidos neste quadro que fazem falta na imagem.
    notados: BTreeSet<usize>,
}

/// Material de uma parcela.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum ChaveMaterial {
    Proprio(u32),
    Troca(usize),
}

/// O que duas instâncias precisam ter igual para sair no mesmo desenho.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct ChaveParte {
    /// Modo (0 opaco, 1 recorte, 2 mistura) e lados (0 um, 1 dois).
    pub modo: u8,
    pub lados: u8,
    pub modelo: usize,
    pub material: ChaveMaterial,
    pub malha: u32,
    pub nivel: u32,
    pub parte: u32,
    /// Instância com expressão própria (0 = malha comum a todas).
    pub propria: u64,
    /// Nó, mais 1, de uma instância marcada (0 = os vértices valem para qualquer nó).
    pub no_proprio: u32,
}

/// Instância, nó próprio, malha, nível e parte.
type ChaveExpressao = (u64, u32, u32, u32, u32);

/// Vértices de uma parte com a expressão de uma instância.
struct Expressao {
    pesos: Vec<u8>,
    vertices: wgpu::Buffer,
    uso: u64,
}

/// Uma parte de um modelo da cena.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Parcela {
    pub chave: ChaveParte,
    /// Primeira pose no buffer.
    pub pose: u32,
    pub limites: Aabb,
    pub sombra: bool,
    /// Aparece na imagem.
    pub vista: bool,
    /// Tem ossos: gente ou bicho.
    pub pele: bool,
    pub destaque: bool,
}

/// Um desenho de modelo.
#[derive(Clone, Debug)]
pub(crate) struct ChamadaModelo {
    pub chave: ChaveParte,
    pub instancias: Range<u32>,
}

/// Junta as parcelas iguais num desenho com instâncias. Ordena `v`.
pub(crate) fn juntar(v: &mut [(ChaveParte, u32)], bases: &mut Vec<u32>) -> Vec<ChamadaModelo> {
    v.sort_unstable();
    let mut out: Vec<ChamadaModelo> = Vec::new();
    for &(chave, pose) in v.iter() {
        let ini = bases.len() as u32;
        bases.push(pose);
        match out.last_mut() {
            Some(c) if c.chave == chave => c.instancias.end = ini + 1,
            _ => out.push(ChamadaModelo {
                chave,
                instancias: ini..ini + 1,
            }),
        }
    }
    out
}

/// Nível de detalhe para o tamanho na tela: o primeiro (mais fino) que serve, ou o mais grosso.
fn escolher_nivel(minimos: impl ExactSizeIterator<Item = f32>, tela: f32) -> usize {
    let n = minimos.len();
    minimos
        .enumerate()
        .find(|(_, m)| tela >= *m)
        .map_or(n.saturating_sub(1), |(i, _)| i)
}

/// Quanto o tamanho na tela precisa passar da divisa para trocar de nível.
const FOLGA_DO_NIVEL: f32 = 0.12;

/// Nível de quem já estava em `antes`: só muda quando passa da divisa com folga.
fn manter_nivel(
    minimos: impl ExactSizeIterator<Item = f32> + Clone,
    tela: f32,
    antes: usize,
) -> usize {
    let fino = escolher_nivel(minimos.clone(), tela * (1.0 + FOLGA_DO_NIVEL));
    let grosso = escolher_nivel(minimos, tela * (1.0 - FOLGA_DO_NIVEL));
    antes.clamp(fino, grosso)
}

/// Canal de UV no vértice: há quatro; um material com cinco transformações diferentes lê o último.
fn canal(c: u8) -> f32 {
    f32::from(c.min(3))
}

fn uniforme(m: &MaterialVisual, tem_normal: bool) -> MaterialUniform {
    let limiar = match m.alfa {
        ModoAlfa::Opaco => -1.0,
        ModoAlfa::Recorte => m.limiar_alfa.clamp(0.01, 1.0),
        // vidro e fumaça projetam sombra só onde são mais opacos
        ModoAlfa::Mistura => 0.5,
    };
    let sem_imagem = if m.tex_cor.is_none() && m.tex_normal.is_none() {
        1.0
    } else {
        0.0
    };
    MaterialUniform {
        cor: m.cor_base.to_array(),
        emissivo: m.emissivo.extend(limiar).to_array(),
        params: [
            m.metalico,
            m.rugosidade,
            m.forca_normal,
            m.forca_oclusao.clamp(0.0, 1.0),
        ],
        sinais: [
            if tem_normal { 1.0 } else { 0.0 },
            f32::from(modo(m)),
            canal(m.canais_uv.emissivo),
            if m.sem_luz { 1.0 } else { 0.0 },
        ],
        canais: [
            canal(m.canais_uv.cor),
            canal(m.canais_uv.metal_rug),
            canal(m.canais_uv.normal),
            canal(m.canais_uv.oclusao),
        ],
        extra: [sem_imagem, 0.0, 0.0, 0.0],
    }
}

fn modo(m: &MaterialVisual) -> u8 {
    match m.alfa {
        ModoAlfa::Opaco => 0,
        ModoAlfa::Recorte => 1,
        ModoAlfa::Mistura => 2,
    }
}

impl CacheModelos {
    pub(crate) fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let uma = |px: [u8; 4]| {
            Niveis {
                largura: 1,
                altura: 1,
                srgb: false,
                modo: ModoAmostra::REPETIR,
                niveis: vec![px.to_vec()],
            }
            .enviar(device, queue)
        };
        Self {
            modelos: BTreeMap::new(),
            trocas: BTreeMap::new(),
            expressoes: BTreeMap::new(),
            marcadas: Default::default(),
            niveis: BTreeMap::new(),
            imagens: BTreeMap::new(),
            neutras: Neutras {
                branca: uma([255; 4]),
                normal: uma([128, 128, 255, 255]),
            },
            quadro: 0,
            notados: BTreeSet::new(),
        }
    }

    /// Imagem branca de 1 px (emissor sem textura).
    pub(crate) fn branca(&self) -> &wgpu::TextureView {
        &self.neutras.branca
    }

    /// (faltam, prontos) entre os pedidos neste quadro que fazem falta na imagem.
    pub(crate) fn pendentes(&self) -> (usize, usize) {
        let usados = (self.notados.iter()).filter_map(|c| self.modelos.get(c));
        let (mut faltam, mut prontos) = (0, 0);
        for (_, s, _) in usados {
            match s {
                Situacao::Pronto(_) => prontos += 1,
                _ => faltam += 1,
            }
        }
        (faltam, prontos)
    }

    pub(crate) fn comecar(&mut self) {
        self.marcadas.comecar();
        self.quadro += 1;
        self.notados.clear();
        let q = self.quadro;
        if q.is_multiple_of(64) {
            self.modelos.retain(|_, (_, _, uso)| *uso + 1200 > q);
            self.trocas.retain(|_, (_, _, uso)| *uso + 1200 > q);
            self.expressoes.retain(|_, e| e.uso + 120 > q);
            self.niveis.retain(|_, (_, uso)| *uso + 120 > q);
            self.imagens.retain(|_, v| v.strong_count() > 0);
        }
    }

    fn material<'a>(
        &self,
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        am: &Amostradores,
        m: &MaterialVisual,
        uniform: Option<wgpu::Buffer>,
        vista: impl Fn(u32) -> Option<(&'a wgpu::TextureView, ModoAmostra)>,
    ) -> MaterialGpu {
        let uniform = uniform.unwrap_or_else(|| {
            let u = uniforme(m, m.tex_normal.and_then(&vista).is_some());
            buffer(
                device,
                "render: material",
                bytemuck::bytes_of(&u),
                wgpu::BufferUsages::UNIFORM,
            )
        });
        let mut entries = vec![wgpu::BindGroupEntry {
            binding: 0,
            resource: uniform.as_entire_binding(),
        }];
        let imagens = [
            (m.tex_cor, &self.neutras.branca),
            (m.tex_metal_rug, &self.neutras.branca),
            (m.tex_normal, &self.neutras.normal),
            (m.tex_oclusao, &self.neutras.branca),
            (m.tex_emissivo, &self.neutras.branca),
        ];
        for (k, (indice, falta)) in imagens.into_iter().enumerate() {
            let achada = indice.and_then(&vista);
            let (view, modo) = match achada {
                Some((v, r)) => (v, r),
                None => (falta, ModoAmostra::REPETIR),
            };
            entries.push(wgpu::BindGroupEntry {
                binding: 1 + k as u32 * 2,
                resource: wgpu::BindingResource::TextureView(view),
            });
            entries.push(wgpu::BindGroupEntry {
                binding: 2 + k as u32 * 2,
                resource: wgpu::BindingResource::Sampler(am.de(modo)),
            });
        }
        let grupo = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("render: material"),
            layout,
            entries: &entries,
        });
        MaterialGpu {
            uniform,
            grupo,
            modo: modo(m),
            lados: m.dois_lados,
        }
    }

    /// Refaz os grupos com os amostradores novos.
    pub(crate) fn refazer_grupos(
        &mut self,
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        am: &Amostradores,
    ) {
        let chaves: Vec<usize> = self.modelos.keys().copied().collect();
        for c in chaves {
            let novos = match self.modelos.get(&c) {
                Some((m, Situacao::Pronto(g), _)) => {
                    let padrao = MaterialVisual::default();
                    let vista = |i: u32| g.texturas.get(i as usize).map(|(v, r)| (&**v, *r));
                    g.materiais
                        .iter()
                        .enumerate()
                        .map(|(k, mg)| {
                            let mv = m.materiais.get(k).unwrap_or(&padrao);
                            self.material(device, layout, am, mv, Some(mg.uniform.clone()), vista)
                        })
                        .collect()
                }
                _ => continue,
            };
            if let Some((_, Situacao::Pronto(g), _)) = self.modelos.get_mut(&c) {
                g.materiais = novos;
            }
        }
        // as trocas voltam no próximo uso
        self.trocas.clear();
    }

    /// Pede o modelo e as trocas dele; devolve se já dá para desenhar.
    pub(crate) fn garantir(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layouts: &super::pipelines::Layouts,
        am: &Amostradores,
        imagens: &mut CacheImagens,
        mc: &ModeloCena,
        esperar: bool,
        verba: &mut usize,
    ) -> bool {
        let limite = device.limits().max_texture_dimension_2d;
        let q = self.quadro;
        let c = chave(&mc.modelo);
        let vez = if imagens.notar {
            self.notados.insert(c);
            Vez::Perto
        } else {
            Vez::Longe
        };
        let (_, situacao, uso) = self.modelos.entry(c).or_insert_with(|| {
            let (tx, rx) = unbounded();
            let copia = mc.modelo.clone();
            crate::tarefas::montar_na_vez(vez, move || {
                let _ = tx.send(preparar(&copia, limite));
            });
            (mc.modelo.clone(), Situacao::Preparando(rx), q)
        });
        *uso = q;
        if let Situacao::Preparando(rx) = situacao {
            let r = if esperar {
                rx.recv().ok()
            } else {
                rx.try_recv().ok()
            };
            match r {
                Some(p) => *situacao = Situacao::Enviando(Box::new(p), Vec::new()),
                None => return false,
            }
        }
        let mut pronto = None;
        if let Situacao::Enviando(p, feitas) = situacao {
            while let Some((n, resumo)) = p.texturas.get(feitas.len()) {
                if let Some(v) = self.imagens.get(resumo).and_then(Weak::upgrade) {
                    feitas.push((v, n.modo));
                    continue;
                }
                if !esperar && n.bytes() > *verba && *verba < ENVIO_POR_QUADRO {
                    return false;
                }
                *verba = verba.saturating_sub(n.bytes());
                let v = Arc::new(n.enviar(device, queue));
                self.imagens.insert(*resumo, Arc::downgrade(&v));
                feitas.push((v, n.modo));
            }
            let malhas = p
                .malhas
                .iter()
                .map(|niveis| {
                    niveis
                        .iter()
                        .map(|(tela, partes)| {
                            let partes = partes.iter().map(|x| ParteGpu {
                                vertices: buffer(
                                    device,
                                    "render: modelo (vértices)",
                                    bytemuck::cast_slice(&x.vertices),
                                    wgpu::BufferUsages::VERTEX,
                                ),
                                indices: buffer(
                                    device,
                                    "render: modelo (índices)",
                                    bytemuck::cast_slice(&x.indices),
                                    wgpu::BufferUsages::INDEX,
                                ),
                                quantos: x.indices.len() as u32,
                                material: x.material,
                                aberta: x.aberta,
                            });
                            (*tela, partes.collect())
                        })
                        .collect()
                })
                .collect();
            pronto = Some((malhas, std::mem::take(feitas)));
        }
        if let Some((malhas, texturas)) = pronto {
            let padrao = MaterialVisual::default();
            let vista = |i: u32| texturas.get(i as usize).map(|(v, r)| (&**v, *r));
            let materiais = mc
                .modelo
                .materiais
                .iter()
                .chain([&padrao])
                .map(|m| self.material(device, &layouts.material, am, m, None, vista))
                .collect();
            let g = ModeloGpu {
                malhas,
                materiais,
                texturas,
                repouso: globais_dos_nos(&mc.modelo, None),
            };
            if let Some((_, s, _)) = self.modelos.get_mut(&c) {
                *s = Situacao::Pronto(Box::new(g));
            }
        }
        // materiais trocados: enquanto as imagens não chegam, vale o do modelo
        for t in mc.trocas.values() {
            let ct = chave(t);
            if let Some((_, _, uso)) = self.trocas.get_mut(&ct) {
                *uso = q;
                for x in &t.texturas {
                    imagens.garantir(device, queue, &layouts.imagem, am, x, esperar, verba);
                }
                continue;
            }
            // pede todas de uma vez, mesmo que a primeira ainda não tenha chegado
            let prontas = t
                .texturas
                .iter()
                .filter(|x| imagens.garantir(device, queue, &layouts.imagem, am, x, esperar, verba))
                .count();
            let todas = prontas == t.texturas.len();
            if todas {
                let vista = |i: u32| {
                    t.texturas
                        .get(i as usize)
                        .and_then(|x| imagens.vista(chave(x)))
                };
                let mg = self.material(device, &layouts.material, am, &t.material, None, vista);
                self.trocas.insert(ct, (t.clone(), mg, q));
            }
        }
        true
    }

    /// Acrescenta as poses do modelo a `poses` e as partes visíveis a `out`. `desvio` = posição
    /// de `poses[0]` no buffer da GPU.
    pub(crate) fn montar(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        mc: &ModeloCena,
        matrizes: &[Mat4],
        pesos: &[f32],
        camera: &CameraPose,
        proj: &Mat4,
        lod: f32,
        alcance: f32,
        desvio: u32,
        poses: &mut Vec<Pose>,
        out: &mut Vec<Parcela>,
    ) {
        let c = chave(&mc.modelo);
        let Some((_, Situacao::Pronto(g), _)) = self.modelos.get(&c) else {
            return;
        };
        let m = &*mc.modelo;
        let nos = fatia(matrizes, &mc.nos);
        let nos = if nos.len() == m.nos.len() {
            nos
        } else {
            &g.repouso
        };
        let pele_pronta = fatia(matrizes, &mc.pele);
        let cor = mc.cor;
        let destaque = f32::from(mc.destaque.code());
        // cor com transparência própria mistura mesmo com material opaco
        let superficie = mc.superficie.code();
        let marcas = mc.marcas.as_deref().filter(|_| mc.chave != 0);
        let celulas = marcas.map_or(0, |s| self.marcadas.por(s));
        let mexida = marcas.and_then(super::marcadas::mexida);
        // preso à câmera: sai do referencial dela agora, com a câmera deste quadro
        let transform = if mc.na_camera.is_some() {
            camera.view_matrix().inverse() * mc.transform
        } else {
            mc.transform
        };
        // acima de 100 a ordem leva a razão entre os campos de visão (ver `clip_na_ordem`)
        let ordem = match (mc.na_camera, camera.projection) {
            (Some(campo), crate::pose::Projection::Perspectiva { fov, .. }) => {
                100.0 + (fov * 0.5).tan() / (campo.clamp(0.2, 2.6) * 0.5).tan()
            }
            (Some(_), _) => 101.0,
            _ => f32::from(mc.ordem),
        };
        // 2 = opaco que se desfaz colado à lente
        let mistura = match mc.some_perto {
            _ if cor[3] < 0.999 => 1.0,
            true => 2.0,
            false => 0.0,
        };
        let por = |poses: &mut Vec<Pose>, mat: Mat4| {
            let mut p = Pose::nova(mat);
            p.cor = cor;
            p.params[0] = ordem;
            p.params[1] = celulas as f32;
            // o vidro racha com o dano da carroceria
            p.params[2] = marcas.map_or(0.0, |s| s.dano);
            p.params[3] = destaque;
            p.estado[2] = mistura;
            p.estado[3] = superficie;
            poses.push(p);
        };
        let pesos = fatia(pesos, &mc.pesos);
        let mut pesos_lidos = 0;
        for (i, no) in m.nos.iter().enumerate() {
            // os pesos vêm nó a nó, só dos que têm formas
            let n_formas = no
                .malha
                .and_then(|k| m.malhas.get(k as usize))
                .map_or(0, |x| x.formas.len());
            // sem pesos do quadro, o nó pode trazer os dele (a malha comum usa os da malha)
            let do_no = &no.pesos;
            let expressao = pesos
                .get(pesos_lidos..pesos_lidos + n_formas)
                .filter(|p| !p.is_empty())
                .or((n_formas > 0 && do_no.len() == n_formas).then_some(&do_no[..]))
                .filter(|_| mc.chave != 0);
            pesos_lidos += n_formas;
            let Some(im) = no.malha.filter(|_| !no.e_colisor()) else {
                continue;
            };
            let (Some(malha), Some(niveis)) =
                (m.malhas.get(im as usize), g.malhas.get(im as usize))
            else {
                continue;
            };
            let pose = desvio + poses.len() as u32;
            let antes = poses.len();
            let pele = no
                .esqueleto
                .and_then(|e| m.esqueletos.get(e as usize))
                .filter(|e| !e.juntas.is_empty());
            let mut limites = Aabb::EMPTY;
            let mut espelhado = false;
            if let Some(e) = pele {
                // os esqueletos vêm em sequência
                let ini: usize = m.esqueletos[..no.esqueleto.unwrap_or(0) as usize]
                    .iter()
                    .map(|e| e.juntas.len())
                    .sum();
                for (k, &j) in e.juntas.iter().enumerate() {
                    let local = pele_pronta.get(ini + k).copied().unwrap_or_else(|| {
                        nos.get(j as usize).copied().unwrap_or(Mat4::IDENTITY)
                            * e.inversas.get(k).copied().unwrap_or(Mat4::IDENTITY)
                    });
                    let mat = transform * local;
                    let b = transformar_caixa(&malha.limites, &mat);
                    limites.grow(b.min);
                    limites.grow(b.max);
                    por(poses, mat);
                }
            } else {
                let mat = transform * nos[i];
                limites = transformar_caixa(&malha.limites, &mat);
                espelhado = mat.determinant() < 0.0;
                por(poses, mat);
            }
            if let Some(p) = expressao {
                // o que as formas empurram para fora da caixa
                let folga: f32 = malha
                    .formas
                    .iter()
                    .zip(p)
                    .map(|(f, w)| f.alcance * w.abs())
                    .sum();
                let folga = folga * transform.x_axis.truncate().length();
                limites.min -= glam::Vec3::splat(folga);
                limites.max += glam::Vec3::splat(folga);
            }
            if mc.na_camera.is_some() {
                // aparece sempre: o campo de visão dele não é o do descarte
                limites = Aabb::new(
                    camera.position - glam::Vec3::splat(0.2),
                    camera.position + glam::Vec3::splat(0.2),
                );
            }
            if distancia(camera.position, &limites) > alcance {
                poses.truncate(antes);
                continue;
            }
            let tela = tamanho_na_tela(&limites, camera, proj) * lod;
            let minimos = niveis.iter().map(|n| n.0);
            let nivel = if mc.chave != 0 && !pele_pronta.is_empty() {
                // personagem: na divisa entre dois níveis ele não fica trocando
                let q = self.quadro;
                let (antes, uso) = (self.niveis.entry((mc.chave, im)))
                    .or_insert_with(|| (escolher_nivel(minimos.clone(), tela), q));
                *antes = manter_nivel(minimos, tela, *antes);
                *uso = q;
                *antes
            } else {
                escolher_nivel(minimos, tela)
            };
            let Some((_, partes)) = niveis.get(nivel) else {
                poses.truncate(antes);
                continue;
            };
            for (k, p) in partes.iter().enumerate() {
                if p.quantos == 0 {
                    continue;
                }
                let troca = mc.trocas.get(&p.material).map(chave);
                let (material, mg) = match troca.and_then(|t| Some((t, self.trocas.get(&t)?))) {
                    Some((t, (_, mg, _))) => (ChaveMaterial::Troca(t), mg),
                    None => match g.materiais.get(p.material as usize) {
                        Some(mg) => (ChaveMaterial::Proprio(p.material), mg),
                        None => continue,
                    },
                };
                let modo = if mistura == 1.0 { 2 } else { mg.modo };
                let mut propria = 0;
                let mut no_proprio = 0;
                if let Some(cpu) = malha.niveis.get(nivel).and_then(|n| n.partes.get(k))
                    && (marcas.is_some() || expressao.is_some() && !cpu.formas.is_empty())
                {
                    let pesos = expressao.filter(|_| !cpu.formas.is_empty()).unwrap_or(&[]);
                    propria = mc.chave;
                    // em degraus que não se veem, para um rosto parado não reenviar
                    let mut resumo: Vec<u8> = pesos
                        .iter()
                        .map(|w| (w.clamp(-1.0, 1.0) * 127.0) as i8 as u8)
                        .collect();
                    if let Some(s) = marcas {
                        resumo.extend((Arc::as_ptr(&s.mapa) as usize as u64).to_le_bytes());
                        let (parte, r) = ((nivel as u32, k as u32), &g.repouso[i]);
                        let amassou = self.marcadas.amassada(m, i, r, cpu, parte, s, mexida);
                        if amassou {
                            resumo.extend(s.revisao_forma.to_le_bytes());
                        } else if pesos.is_empty() {
                            // só o índice da célula: igual em todos os objetos deste modelo
                            propria = Arc::as_ptr(&s.mapa) as usize as u64;
                        }
                    }
                    // dois nós podem usar a mesma malha (as rodas), cada um com as suas células
                    let quem = if marcas.is_some() { i as u32 + 1 } else { 0 };
                    let ch = (propria, quem, im, nivel as u32, k as u32);
                    no_proprio = quem;
                    let q = self.quadro;
                    match self.expressoes.get_mut(&ch) {
                        Some(e) if e.pesos == resumo => e.uso = q,
                        velho => {
                            let mut v = vertices(cpu, pesos);
                            if let Some(s) = marcas {
                                let nivel = (nivel as u32, k as u32);
                                let r = &g.repouso[i];
                                self.marcadas.marcar(&mut v, m, i, r, cpu, nivel, s, mexida);
                            }
                            let v: &[u8] = bytemuck::cast_slice(&v);
                            // o mesmo lugar da placa serve: criar outro a cada quadro de batida ou fala custa
                            match velho {
                                Some(e) if e.vertices.size() == v.len() as u64 => {
                                    queue.write_buffer(&e.vertices, 0, v);
                                    (e.pesos, e.uso) = (resumo, q);
                                }
                                _ => {
                                    let uso =
                                        wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST;
                                    let nome = "render: modelo (expressão)";
                                    let e = Expressao {
                                        pesos: resumo,
                                        vertices: buffer(device, nome, v, uso),
                                        uso: q,
                                    };
                                    self.expressoes.insert(ch, e);
                                }
                            }
                        }
                    }
                }
                out.push(Parcela {
                    chave: ChaveParte {
                        modo,
                        // o espelhamento inverte a volta dos triângulos
                        lados: u8::from(espelhado || mg.lados.dois(p.aberta)),
                        modelo: c,
                        material,
                        malha: im,
                        nivel: nivel as u32,
                        parte: k as u32,
                        propria,
                        no_proprio,
                    },
                    pose,
                    limites,
                    sombra: !mc.sem_sombra,
                    vista: !mc.so_sombra,
                    pele: !mc.pele.is_empty(),
                    destaque: mc.destaque != Highlight::Nenhum,
                });
            }
        }
    }

    /// Liga material e buffers e desenha. Os pipelines são de quem chama.
    pub(crate) fn desenhar(&self, pass: &mut wgpu::RenderPass<'_>, c: &ChamadaModelo) {
        let k = &c.chave;
        let Some((_, Situacao::Pronto(g), _)) = self.modelos.get(&k.modelo) else {
            return;
        };
        let Some(p) = g
            .malhas
            .get(k.malha as usize)
            .and_then(|m| m.get(k.nivel as usize))
            .and_then(|(_, p)| p.get(k.parte as usize))
        else {
            return;
        };
        let mg = match k.material {
            ChaveMaterial::Proprio(i) => g.materiais.get(i as usize),
            ChaveMaterial::Troca(t) => self.trocas.get(&t).map(|(_, m, _)| m),
        };
        let Some(mg) = mg else {
            return;
        };
        pass.set_bind_group(1, &mg.grupo, &[]);
        let propria = self
            .expressoes
            .get(&(k.propria, k.no_proprio, k.malha, k.nivel, k.parte));
        let v = match propria {
            Some(e) if k.propria != 0 => &e.vertices,
            _ => &p.vertices,
        };
        pass.set_vertex_buffer(0, v.slice(..));
        pass.set_index_buffer(p.indices.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..p.quantos, 0, c.instancias.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nivel_pelo_tamanho() {
        let n = [0.5, 0.2, 0.05];
        let e = |t| escolher_nivel(n.into_iter(), t);
        assert_eq!((e(0.9), e(0.3), e(0.06), e(0.001)), (0, 1, 2, 2));
        assert_eq!(escolher_nivel([].into_iter(), 1.0), 0);
    }

    #[test]
    fn nivel_nao_oscila_na_divisa() {
        let n = [0.5, 0.2, 0.0];
        let m = |t, antes| manter_nivel(n.into_iter(), t, antes);
        assert_eq!((m(0.49, 0), m(0.51, 1)), (0, 1));
        assert_eq!((m(0.43, 0), m(0.58, 1)), (1, 0));
        // longe da divisa vale o de sempre, venha de onde vier
        assert_eq!((m(0.9, 2), m(0.01, 0)), (0, 2));
    }

    #[test]
    fn instancias_iguais_num_desenho() {
        let k = |parte, modo| ChaveParte {
            modo,
            lados: 0,
            modelo: 1,
            material: ChaveMaterial::Proprio(0),
            malha: 0,
            nivel: 0,
            parte,
            propria: 0,
            no_proprio: 0,
        };
        let mut v = vec![(k(0, 0), 5), (k(1, 0), 5), (k(0, 0), 9), (k(0, 1), 7)];
        let mut bases = vec![0];
        let c = juntar(&mut v, &mut bases);
        assert_eq!(c.len(), 3);
        assert_eq!((c[0].instancias.clone(), &bases[1..3]), (1..3, &[5, 9][..]));
    }

    #[test]
    fn preparo_descarta_indice_invalido() {
        let m = Modelo {
            malhas: vec![visual::Malha {
                niveis: vec![NivelMalha {
                    tela_min: 0.0,
                    partes: vec![Parte {
                        material: Some(9),
                        posicoes: vec![glam::Vec3::ZERO; 3],
                        indices: vec![0, 1, 2, 0, 1, 7],
                        ..Default::default()
                    }],
                }],
                ..Default::default()
            }],
            ..Default::default()
        };
        let p = preparar(&m, 4096);
        assert_eq!(p.malhas[0][0].1[0].indices, vec![0, 1, 2]);
        assert_eq!(p.malhas[0][0].1[0].material, 0);
    }
}
