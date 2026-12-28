//! Resolve o ar dos fogos próximos na placa, em passos de 1/60 s (`ar_do_fogo.wgsl`).

use super::chamas::{canto, gravar, textura};
use crate::extract::ar_do_fogo::GRADE;
use crate::extract::chamas::ChamaCena;
use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use std::sync::Arc;

/// Lugares na pilha: os vivos e os de que uma grade nova ainda herda.
const LUGARES: usize = 8;
/// Tempo para trocar o campo parado pelo ar, ou o contrário, s.
const TROCA_S: f32 = 0.5;
/// Duração de um passo do ar, s, e quantos cabem num quadro.
const PASSO_S: f32 = 1.0 / 60.0;
const PASSOS_MAX: u32 = 4;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
struct FogoGpu {
    origem: [f32; 4],
    vento: [f32; 4],
    jeito: [f32; 4],
    antes_a: [f32; 4],
    antes_b: [f32; 4],
    quais: [f32; 4],
    campo_origem: [f32; 4],
    campo_atlas: [f32; 4],
}

#[derive(Clone, Debug)]
struct Lugar {
    id: u64,
    origem: Vec3,
    celula: f32,
    fonte: Arc<Vec<[u8; 2]>>,
    /// Quanto do desenho é do ar.
    troca: f32,
}

struct Passo {
    pipeline: wgpu::ComputePipeline,
    grupos: Vec<wgpu::BindGroup>,
}

pub(crate) struct ArGpu {
    lugares: [Option<Lugar>; LUGARES],
    fonte: wgpu::Texture,
    pub ar: wgpu::TextureView,
    /// Combustível, calor e idade: a metade lida troca a cada passo.
    pub gas: [wgpu::TextureView; 2],
    pub paridade: usize,
    /// Paridade no começo do quadro.
    inicio: usize,
    fogos: [wgpu::Buffer; 2],
    giro: Passo,
    leva: Passo,
    sobra: Passo,
    pressao: Passo,
    acerta: Passo,
    tempo: Option<f32>,
    /// O que gravar neste quadro.
    passos: u32,
    voltas: u32,
    camadas: u32,
    /// Células vezes passadas do quadro, em milhões, e há quantos quadros é igual: a medida da placa chega atrasada.
    carga: (f32, u32),
    /// Tempo da placa por milhão, ms, amaciado.
    pub por_milhao: Option<f32>,
}

fn vista(t: &wgpu::Texture) -> wgpu::TextureView {
    t.create_view(&Default::default())
}

impl ArGpu {
    pub(crate) fn new(
        device: &wgpu::Device,
        campos: &wgpu::TextureView,
        ruido: &wgpu::TextureView,
        liso: &wgpu::Sampler,
        volta: &wgpu::Sampler,
        fonte_wgsl: &str,
    ) -> Self {
        let lado = [
            GRADE[0] as u32,
            GRADE[1] as u32,
            (GRADE[2] * LUGARES) as u32,
        ];
        let uso = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING;
        let nova = |rotulo, formato| textura(device, rotulo, lado, formato, uso);
        use wgpu::TextureFormat as F;
        let fonte = textura(
            device,
            "render: fogo, fonte e paredes",
            lado,
            F::Rg8Unorm,
            wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        );
        let ar: [_; 2] = std::array::from_fn(|_| vista(&nova("render: fogo, ar", F::Rgba16Float)));
        let gas: [_; 2] =
            std::array::from_fn(|_| vista(&nova("render: fogo, gás", F::Rgba16Float)));
        let giro_t = vista(&nova("render: fogo, giro", F::Rgba16Float));
        let sobra_t = vista(&nova("render: fogo, sobra", F::Rg32Float));
        let pressao_t: [_; 2] =
            std::array::from_fn(|_| vista(&nova("render: fogo, pressão", F::R32Float)));
        let fogos: [_; 2] = std::array::from_fn(|_| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("render: fogo, grades"),
                size: (LUGARES * size_of::<FogoGpu>()) as u64,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        });
        let modulo = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("render_ar_do_fogo.wgsl"),
            source: wgpu::ShaderSource::Wgsl(fonte_wgsl.into()),
        });
        let vista_fonte = vista(&fonte);
        type Recurso<'a> = (u32, wgpu::BindingResource<'a>);
        // `variantes`: os recursos dos três grupos, um jogo por variante
        let passo = |entrada: &str, variantes: &[[Vec<Recurso<'_>>; 3]]| {
            let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entrada),
                layout: None,
                module: &modulo,
                entry_point: Some(entrada),
                compilation_options: Default::default(),
                cache: None,
            });
            let grupos = (variantes.iter())
                .flat_map(|v| v.iter().enumerate())
                .map(|(g, recursos)| {
                    let entradas: Vec<_> = (recursos.iter())
                        .map(|(binding, r)| wgpu::BindGroupEntry {
                            binding: *binding,
                            resource: r.clone(),
                        })
                        .collect();
                    device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some(entrada),
                        layout: &pipeline.get_bind_group_layout(g as u32),
                        entries: &entradas,
                    })
                })
                .collect();
            Passo { pipeline, grupos }
        };
        let t = |v| wgpu::BindingResource::TextureView(v);
        let a = |s| wgpu::BindingResource::Sampler(s);
        let b = |k: usize| fogos[k].as_entire_binding();
        let giro = passo(
            "cs_giro",
            &[[vec![(0, b(1))], vec![(0, t(&ar[0]))], vec![(0, t(&giro_t))]]],
        );
        // variante = 2 × passo seguinte + paridade do gás
        let leva: Vec<_> = (0..4)
            .map(|v| {
                let (depois, par) = (v / 2, v % 2);
                [
                    vec![
                        (0, b(depois)),
                        (1, t(&vista_fonte)),
                        (2, a(liso)),
                        (3, a(volta)),
                        (4, t(ruido)),
                        (5, t(campos)),
                    ],
                    vec![(0, t(&ar[0])), (1, t(&gas[par])), (2, t(&giro_t))],
                    vec![(0, t(&ar[1])), (1, t(&gas[1 - par]))],
                ]
            })
            .collect();
        let leva = passo("cs_leva", &leva);
        let sobra: Vec<_> = (0..2)
            .map(|par| {
                [
                    vec![(0, b(1)), (1, t(&vista_fonte))],
                    vec![(0, t(&ar[1])), (1, t(&gas[1 - par]))],
                    vec![(3, t(&sobra_t))],
                ]
            })
            .collect();
        let sobra = passo("cs_sobra", &sobra);
        let pressao: Vec<_> = (0..2)
            .map(|k: usize| {
                [
                    vec![(0, b(1))],
                    vec![(3, t(&pressao_t[k])), (4, t(&sobra_t))],
                    vec![(2, t(&pressao_t[1 - k]))],
                ]
            })
            .collect();
        let pressao = passo("cs_pressao", &pressao);
        let acerta = passo(
            "cs_acerta",
            &[[
                vec![(0, b(1))],
                vec![(0, t(&ar[1])), (3, t(&pressao_t[0])), (4, t(&sobra_t))],
                vec![(0, t(&ar[0]))],
            ]],
        );
        let [ar, _] = ar;
        Self {
            lugares: Default::default(),
            fonte,
            ar,
            gas,
            paridade: 0,
            inicio: 0,
            fogos,
            giro,
            leva,
            sobra,
            pressao,
            acerta,
            tempo: None,
            passos: 0,
            voltas: 0,
            camadas: 0,
            carga: (0.0, 0),
            por_milhao: None,
        }
    }

    /// Arruma as grades das chamas `quais` (as que têm ar) e diz o lugar de cada uma e quanto do desenho é dela.
    /// `teto` = quantas a qualidade permite, das mais importantes; as que sobram voltam aos poucos ao campo parado; `voltas` = iterações da pressão.
    pub(crate) fn preparar(
        &mut self,
        fila: &wgpu::Queue,
        chamas: &[ChamaCena],
        quais: &[u32],
        tempo: f32,
        (teto, voltas): (u32, u32),
    ) -> Vec<Option<(usize, f32)>> {
        let mut deram = vec![None; quais.len()];
        let mut fogos = [[FogoGpu::default(); LUGARES]; 2];
        let antes = self.lugares.clone();
        let onde = |id: u64| {
            (antes.iter()).position(|l| id != 0 && l.as_ref().is_some_and(|l| l.id == id))
        };
        let pedidos: Vec<(usize, &ChamaCena)> = (quais.iter().enumerate())
            .map(|(k, &i)| (k, &chamas[i as usize]))
            .filter(|(_, c)| c.ar.is_some())
            .collect();
        // o que ninguém usa nem herda fica livre
        let mut livre: Vec<bool> = (antes.iter())
            .map(|l| {
                let Some(l) = l else { return true };
                !(pedidos.iter())
                    .filter_map(|(_, c)| c.ar.as_ref())
                    .any(|a| a.id == l.id || a.herda.contains(&l.id))
            })
            .collect();
        let mut novos: [Option<Lugar>; LUGARES] = Default::default();
        let passou = self.tempo.map_or(0.0, |t| tempo - t);
        let anda = passou.clamp(0.0, 1.0) / TROCA_S;
        let mut nasceu = false;
        for (k, c) in pedidos {
            let Some(a) = c.ar.as_ref() else {
                continue;
            };
            let velho = onde(a.id);
            // a grade que continua de outras continua também a troca delas
            let vinha = (velho.into_iter())
                .chain(a.herda.iter().filter_map(|h| onde(*h)))
                .filter_map(|k| Some(antes[k].as_ref()?.troca))
                .fold(0.0, f32::max);
            let quer = a.ordem < teto;
            let troca = if quer { vinha + anda } else { vinha - anda }.clamp(0.0, 1.0);
            if !quer && troca <= 0.0 {
                continue;
            }
            let Some(lugar) = velho.or_else(|| livre.iter().position(|l| *l)) else {
                continue;
            };
            livre[lugar] = false;
            nasceu |= velho.is_none();
            if velho.is_none_or(|v| {
                !antes[v]
                    .as_ref()
                    .is_some_and(|l| Arc::ptr_eq(&l.fonte, &a.fonte))
            }) {
                gravar(
                    fila,
                    &self.fonte,
                    [0, 0, (lugar * GRADE[2]) as u32],
                    GRADE.map(|v| v as u32),
                    bytemuck::cast_slice(&a.fonte),
                    2,
                );
            }
            let v4 = |p: Vec3, w: f32| p.extend(w).to_array();
            let base = FogoGpu {
                origem: v4(a.origem, a.celula),
                // o tempo de subir a altura da chama com o empuxo dela
                vento: v4(a.vento, (0.44 * a.altura.sqrt()).max(0.1)),
                jeito: [1.0, a.altura, (a.id % 97) as f32 / 97.0, 0.0],
                antes_a: v4(a.origem, a.celula),
                antes_b: [0.0; 4],
                quais: [lugar as f32, 0.0, tempo, PASSO_S],
                // vazão que dá a altura (número de Froude), repartida pelo que solta gás
                campo_atlas: [0.0, 0.0, 0.0, a.altura.powf(2.5) / a.volume.max(1e-6)],
                ..FogoGpu::default()
            };
            fogos[1][lugar] = base;
            let mut primeiro = base;
            if velho.is_none() {
                let de = |id: u64| {
                    let k = onde(id)?;
                    let l = antes[k].as_ref()?;
                    Some((k as f32, v4(l.origem, l.celula)))
                };
                let (h0, h1) = (de(a.herda[0]), de(a.herda[1]));
                primeiro.antes_a = h0.map_or([0.0; 4], |h| h.1);
                primeiro.antes_b = h1.map_or([0.0; 4], |h| h.1);
                primeiro.quais[0] = h0.map_or(0.0, |h| h.0);
                primeiro.quais[1] = h1.map_or(0.0, |h| h.0);
                primeiro.jeito[3] = f32::from(u8::from(h0.is_none() && h1.is_none()));
                let g = canto(k);
                primeiro.campo_origem = v4(c.origem, c.celula);
                primeiro.campo_atlas = [g[0] as f32, g[1] as f32, g[2] as f32, base.campo_atlas[3]];
            }
            fogos[0][lugar] = primeiro;
            novos[lugar] = Some(Lugar {
                id: a.id,
                origem: a.origem,
                celula: a.celula,
                fonte: a.fonte.clone(),
                troca,
            });
            deram[k] = Some((lugar, troca));
        }
        self.lugares = novos;
        self.passos = if !(0.0..1.0).contains(&passou) {
            // salto de tempo: um passo basta para seguir dali
            self.tempo = Some(tempo);
            1
        } else {
            let n = (passou / PASSO_S + 0.01) as u32;
            self.tempo = Some(match self.tempo {
                // quadro lento não acumula atraso
                Some(t) if n <= PASSOS_MAX => t + n as f32 * PASSO_S,
                _ => tempo,
            });
            n.min(PASSOS_MAX)
        };
        if nasceu {
            self.passos = self.passos.max(1);
        }
        let ultimo = self.lugares.iter().rposition(Option::is_some);
        self.camadas = ultimo.map_or(0, |k| ((k + 1) * GRADE[2]) as u32);
        // par: a pressão termina na textura em que começou
        self.voltas = voltas.next_multiple_of(2);
        if self.camadas > 0 && self.passos > 0 {
            for (buf, f) in self.fogos.iter().zip(&fogos) {
                fila.write_buffer(buf, 0, bytemuck::cast_slice(f));
            }
            self.inicio = self.paridade;
            self.paridade = (self.paridade + self.passos as usize) % 2;
        } else {
            self.passos = 0;
        }
        let celulas = (GRADE[0] * GRADE[1]) as f32 * self.camadas as f32 / 1.0e6;
        let carga = celulas * self.passos as f32 * (4 + self.voltas) as f32;
        self.carga = (
            carga,
            if carga == self.carga.0 {
                self.carga.1 + 1
            } else {
                0
            },
        );
        deram
    }

    /// Tempo que o ar levou na placa, ms: diz o quanto ela é rápida.
    pub(crate) fn medido(&mut self, ms: f32) {
        let (carga, iguais) = self.carga;
        if iguais < 4 || carga <= 0.0 {
            return;
        }
        let agora = ms / carga;
        self.por_milhao = Some(self.por_milhao.map_or(agora, |v| v + (agora - v) * 0.1));
    }

    /// Grava os passos do quadro.
    pub(crate) fn gravar(&self, encoder: &mut wgpu::CommandEncoder) {
        if self.passos == 0 {
            return;
        }
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("render: ar do fogo"),
            timestamp_writes: None,
        });
        let [x, y] = [GRADE[0], GRADE[1]].map(|n| (n as u32).div_ceil(4));
        let z = self.camadas.div_ceil(4);
        let mut par = self.inicio;
        let mut roda = |p: &Passo, variante: usize| {
            pass.set_pipeline(&p.pipeline);
            for g in 0..3 {
                pass.set_bind_group(g as u32, &p.grupos[variante * 3 + g], &[]);
            }
            pass.dispatch_workgroups(x, y, z);
        };
        for k in 0..self.passos {
            roda(&self.giro, 0);
            roda(&self.leva, usize::from(k > 0) * 2 + par);
            roda(&self.sobra, par);
            for j in 0..self.voltas {
                roda(&self.pressao, (j % 2) as usize);
            }
            roda(&self.acerta, 0);
            par = 1 - par;
        }
    }
}
