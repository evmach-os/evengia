//! Políticas pequenas: perceptron multicamadas (MLP) denso.
//!
//! Os parâmetros ficam num único vetor plano (bom para neuroevolução, estratégias de evolução,
//! genoma e exportação ONNX). Camada a camada, o layout é: pesos `W` em ordem de linhas
//! (`saídas × entradas`, a linha `o` tem os pesos que chegam ao neurônio `o`) seguidos do viés
//! `b` (`saídas`). É o mesmo layout do `Gemm` do ONNX com `transB = 1` e do `nn.Linear` do PyTorch.
//!
//! Ordem das contas (fixa, para que o passo único, o lote sequencial e o lote paralelo deem o
//! mesmo resultado bit a bit): `acc = 0; para i em 0..entradas { acc += W[o,i] * x[i] }`,
//! depois `y[o] = ativação(acc + b[o])`.

use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use sim_core::DetRng;

/// Função de ativação de uma camada.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Activation {
    /// Identidade (saída linear).
    #[default]
    Linear,
    /// Tangente hiperbólica, em (-1, 1).
    Tanh,
    /// Retificador `max(x, 0)`.
    Relu,
    /// Logística `1 / (1 + e^-x)`, em (0, 1).
    Sigmoid,
}

impl Activation {
    /// Todas, na ordem dos códigos da GPU.
    pub const ALL: [Activation; 4] = [
        Activation::Linear,
        Activation::Tanh,
        Activation::Relu,
        Activation::Sigmoid,
    ];

    /// Aplica a ativação a um valor.
    #[inline]
    pub fn apply(self, x: f32) -> f32 {
        match self {
            Activation::Linear => x,
            Activation::Tanh => x.tanh(),
            Activation::Relu => {
                if x > 0.0 {
                    x
                } else {
                    0.0
                }
            }
            Activation::Sigmoid => 1.0 / (1.0 + (-x).exp()),
        }
    }

    /// Código numérico usado no shader da GPU (0 linear, 1 tanh, 2 relu, 3 sigmoid).
    pub fn code(self) -> u32 {
        match self {
            Activation::Linear => 0,
            Activation::Tanh => 1,
            Activation::Relu => 2,
            Activation::Sigmoid => 3,
        }
    }

    /// Nome curto (`linear`, `tanh`, `relu`, `sigmoid`).
    pub fn name(self) -> &'static str {
        match self {
            Activation::Linear => "linear",
            Activation::Tanh => "tanh",
            Activation::Relu => "relu",
            Activation::Sigmoid => "sigmoid",
        }
    }

    /// Lê o nome curto (sem diferenciar maiúsculas).
    pub fn from_name(name: &str) -> Option<Self> {
        let n = name.trim().to_ascii_lowercase();
        Activation::ALL.into_iter().find(|a| a.name() == n)
    }
}

/// Erros de forma e de parâmetros de um [`Mlp`].
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum MlpError {
    /// A forma pedida não forma uma rede válida.
    #[error("forma de MLP inválida: {0}")]
    InvalidShape(String),
    /// O vetor de parâmetros não tem o tamanho que a forma exige.
    #[error("quantidade de parâmetros errada: a forma pede {expected}, vieram {got}")]
    ParamCount {
        /// Esperado pela forma.
        expected: usize,
        /// Recebido.
        got: usize,
    },
    /// Duas redes (ou uma rede e um delta) com formas diferentes.
    #[error("formas de MLP incompatíveis: {0}")]
    Incompatible(String),
}

/// Uma camada densa: tamanhos e ativação.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Layer {
    /// Entradas da camada.
    pub inputs: usize,
    /// Saídas (neurônios) da camada.
    pub outputs: usize,
    /// Ativação aplicada à saída.
    pub activation: Activation,
}

impl Layer {
    /// Parâmetros da camada (pesos + vieses).
    pub fn num_params(&self) -> usize {
        self.inputs * self.outputs + self.outputs
    }
}

/// Forma de um MLP: a sequência de camadas, sem os valores dos parâmetros.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MlpShape {
    layers: Vec<Layer>,
}

impl MlpShape {
    /// Forma a partir dos tamanhos (`[entradas, ocultas..., saídas]`) e de uma ativação por
    /// camada (`tamanhos.len() - 1` ativações).
    pub fn new(sizes: &[usize], activations: &[Activation]) -> Result<Self, MlpError> {
        if sizes.len() < 2 {
            return Err(MlpError::InvalidShape(
                "são precisos ao menos dois tamanhos (entradas e saídas)".into(),
            ));
        }
        if activations.len() != sizes.len() - 1 {
            return Err(MlpError::InvalidShape(format!(
                "{} camadas pedem {} ativações, vieram {}",
                sizes.len() - 1,
                sizes.len() - 1,
                activations.len()
            )));
        }
        if let Some(i) = sizes.iter().position(|&s| s == 0) {
            return Err(MlpError::InvalidShape(format!("o tamanho {i} é zero")));
        }
        let layers = sizes
            .windows(2)
            .zip(activations)
            .map(|(w, &activation)| Layer {
                inputs: w[0],
                outputs: w[1],
                activation,
            })
            .collect();
        Ok(Self { layers })
    }

    /// Forma a partir de camadas já montadas (confere o encadeamento dos tamanhos).
    pub fn from_layers(layers: Vec<Layer>) -> Result<Self, MlpError> {
        if layers.is_empty() {
            return Err(MlpError::InvalidShape("nenhuma camada".into()));
        }
        for (i, l) in layers.iter().enumerate() {
            if l.inputs == 0 || l.outputs == 0 {
                return Err(MlpError::InvalidShape(format!(
                    "a camada {i} tem tamanho zero"
                )));
            }
            if i > 0 && layers[i - 1].outputs != l.inputs {
                return Err(MlpError::InvalidShape(format!(
                    "a camada {} sai com {} e a camada {i} entra com {}",
                    i - 1,
                    layers[i - 1].outputs,
                    l.inputs
                )));
            }
        }
        Ok(Self { layers })
    }

    /// As camadas.
    pub fn layers(&self) -> &[Layer] {
        &self.layers
    }

    /// Entradas da rede.
    pub fn inputs(&self) -> usize {
        self.layers[0].inputs
    }

    /// Saídas da rede.
    pub fn outputs(&self) -> usize {
        self.layers[self.layers.len() - 1].outputs
    }

    /// Total de parâmetros.
    pub fn num_params(&self) -> usize {
        self.layers.iter().map(Layer::num_params).sum()
    }

    /// Maior largura (entradas ou saídas de qualquer camada): tamanho dos buffers de trabalho.
    pub fn max_width(&self) -> usize {
        self.layers
            .iter()
            .map(|l| l.inputs.max(l.outputs))
            .max()
            .unwrap_or(0)
    }

    /// Tamanhos `[entradas, ocultas..., saídas]`.
    pub fn sizes(&self) -> Vec<usize> {
        let mut s = vec![self.inputs()];
        s.extend(self.layers.iter().map(|l| l.outputs));
        s
    }

    /// Impressão digital estável da forma (FNV-1a), para conferir compatibilidade de deltas.
    pub fn fingerprint(&self) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mut mix = |v: u64| {
            for b in v.to_le_bytes() {
                h ^= b as u64;
                h = h.wrapping_mul(0x0100_0000_01b3);
            }
        };
        mix(self.layers.len() as u64);
        for l in &self.layers {
            mix(l.inputs as u64);
            mix(l.outputs as u64);
            mix(l.activation.code() as u64);
        }
        h
    }
}

/// Vista de uma camada com os seus parâmetros.
#[derive(Clone, Copy, Debug)]
pub struct LayerView<'a> {
    /// A camada.
    pub layer: Layer,
    /// Pesos, `saídas × entradas` em ordem de linhas.
    pub weights: &'a [f32],
    /// Vieses, `saídas`.
    pub bias: &'a [f32],
}

/// Dados serializados de um [`Mlp`] (conferidos ao ler).
#[derive(Clone, Debug, Serialize, Deserialize)]
struct MlpData {
    shape: MlpShape,
    params: Vec<f32>,
}

impl TryFrom<MlpData> for Mlp {
    type Error = MlpError;

    fn try_from(d: MlpData) -> Result<Self, Self::Error> {
        let shape = MlpShape::from_layers(d.shape.layers)?;
        Mlp::from_params(shape, d.params)
    }
}

impl From<Mlp> for MlpData {
    fn from(m: Mlp) -> Self {
        Self {
            shape: m.shape,
            params: m.params,
        }
    }
}

/// Perceptron multicamadas denso, com parâmetros num vetor plano.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "MlpData", into = "MlpData")]
pub struct Mlp {
    shape: MlpShape,
    params: Vec<f32>,
}

impl Mlp {
    /// Rede com todos os parâmetros em zero.
    pub fn zeros(shape: MlpShape) -> Self {
        let n = shape.num_params();
        Self {
            shape,
            params: vec![0.0; n],
        }
    }

    /// Rede com os parâmetros dados (tamanho conferido).
    pub fn from_params(shape: MlpShape, params: Vec<f32>) -> Result<Self, MlpError> {
        let expected = shape.num_params();
        if params.len() != expected {
            return Err(MlpError::ParamCount {
                expected,
                got: params.len(),
            });
        }
        Ok(Self { shape, params })
    }

    /// Rede com inicialização aleatória determinística: pesos normais com desvio de Xavier
    /// (`sqrt(2 / (entradas + saídas))`) nas camadas tanh, sigmoid e linear e de He
    /// (`sqrt(2 / entradas)`) nas ReLU; vieses em zero.
    pub fn random(shape: MlpShape, rng: &mut DetRng) -> Self {
        let mut m = Self::zeros(shape);
        m.randomize(rng);
        m
    }

    /// Atalho: `entradas → ocultas... → saídas`, com `oculta` nas camadas escondidas e `saida`
    /// na última.
    pub fn with_hidden(
        inputs: usize,
        hidden: &[usize],
        outputs: usize,
        hidden_activation: Activation,
        output_activation: Activation,
        rng: &mut DetRng,
    ) -> Result<Self, MlpError> {
        let mut sizes = vec![inputs];
        sizes.extend_from_slice(hidden);
        sizes.push(outputs);
        let mut acts = vec![hidden_activation; hidden.len()];
        acts.push(output_activation);
        Ok(Self::random(MlpShape::new(&sizes, &acts)?, rng))
    }

    /// Sorteia de novo todos os parâmetros (ver [`Mlp::random`]).
    pub fn randomize(&mut self, rng: &mut DetRng) {
        let mut off = 0;
        for l in &self.shape.layers {
            let std = match l.activation {
                Activation::Relu => (2.0 / l.inputs as f32).sqrt(),
                _ => (2.0 / (l.inputs + l.outputs) as f32).sqrt(),
            };
            let nw = l.inputs * l.outputs;
            for w in &mut self.params[off..off + nw] {
                *w = rng.normal() * std;
            }
            for b in &mut self.params[off + nw..off + nw + l.outputs] {
                *b = 0.0;
            }
            off += l.num_params();
        }
    }

    /// A forma.
    pub fn shape(&self) -> &MlpShape {
        &self.shape
    }

    /// As camadas.
    pub fn layers(&self) -> &[Layer] {
        &self.shape.layers
    }

    /// Entradas.
    pub fn inputs(&self) -> usize {
        self.shape.inputs()
    }

    /// Saídas.
    pub fn outputs(&self) -> usize {
        self.shape.outputs()
    }

    /// Total de parâmetros.
    pub fn num_params(&self) -> usize {
        self.params.len()
    }

    /// Maior largura de camada.
    pub fn max_width(&self) -> usize {
        self.shape.max_width()
    }

    /// Parâmetros (vetor plano).
    pub fn params(&self) -> &[f32] {
        &self.params
    }

    /// Parâmetros para escrita.
    pub fn params_mut(&mut self) -> &mut [f32] {
        &mut self.params
    }

    /// Troca todos os parâmetros (tamanho conferido).
    pub fn set_params(&mut self, params: &[f32]) -> Result<(), MlpError> {
        if params.len() != self.params.len() {
            return Err(MlpError::ParamCount {
                expected: self.params.len(),
                got: params.len(),
            });
        }
        self.params.copy_from_slice(params);
        Ok(())
    }

    /// Consome a rede e devolve o vetor de parâmetros.
    pub fn into_params(self) -> Vec<f32> {
        self.params
    }

    /// Cada camada com os seus pesos e vieses.
    pub fn layer_views(&self) -> impl Iterator<Item = LayerView<'_>> + '_ {
        let mut off = 0;
        self.shape.layers.iter().map(move |&layer| {
            let nw = layer.inputs * layer.outputs;
            let v = LayerView {
                layer,
                weights: &self.params[off..off + nw],
                bias: &self.params[off + nw..off + nw + layer.outputs],
            };
            off += layer.num_params();
            v
        })
    }

    /// Distância RMS entre os parâmetros de duas redes da mesma forma.
    pub fn distance(&self, other: &Mlp) -> Result<f32, MlpError> {
        if self.shape != other.shape {
            return Err(MlpError::Incompatible(format!(
                "{:?} contra {:?}",
                self.shape.sizes(),
                other.shape.sizes()
            )));
        }
        Ok(param_distance(&self.params, &other.params))
    }

    /// Passo único sem alocação: `input` com [`Mlp::inputs`] valores, `output` com
    /// [`Mlp::outputs`].
    ///
    /// # Pânico
    /// Se os tamanhos de `input` ou `output` não baterem com a rede.
    pub fn forward(&self, input: &[f32], output: &mut [f32], scratch: &mut Scratch) {
        assert_eq!(input.len(), self.inputs(), "entrada com tamanho errado");
        assert_eq!(output.len(), self.outputs(), "saída com tamanho errado");
        scratch.ensure(self.max_width());
        let Scratch { a, b } = scratch;
        let (mut cur, mut next) = (a.as_mut_slice(), b.as_mut_slice());
        cur[..input.len()].copy_from_slice(input);
        let mut off = 0;
        for l in &self.shape.layers {
            let nw = l.inputs * l.outputs;
            let w = &self.params[off..off + nw];
            let bias = &self.params[off + nw..off + nw + l.outputs];
            dense_dot(
                w,
                bias,
                &cur[..l.inputs],
                &mut next[..l.outputs],
                l.activation,
            );
            std::mem::swap(&mut cur, &mut next);
            off += l.num_params();
        }
        output.copy_from_slice(&cur[..output.len()]);
    }

    /// Passo único que aloca a saída (conveniência fora de laços quentes).
    pub fn forward_vec(&self, input: &[f32]) -> Vec<f32> {
        let mut out = vec![0.0; self.outputs()];
        let mut s = Scratch::for_mlp(self);
        self.forward(input, &mut out, &mut s);
        out
    }

    /// Lote sequencial sem alocação por passo: `input` com `lote × entradas` valores (linha a
    /// linha) e `output` com `lote × saídas`. Mesmo resultado, bit a bit, que [`Mlp::forward`]
    /// linha a linha.
    ///
    /// # Pânico
    /// Se os tamanhos não forem múltiplos coerentes das entradas e saídas da rede.
    pub fn forward_batch(&self, input: &[f32], output: &mut [f32], scratch: &mut BatchScratch) {
        let rows = self.check_batch(input, output);
        scratch.prepare(self, rows, false);
        let BatchScratch {
            transposed, blocks, ..
        } = scratch;
        self.forward_rows_t(transposed, input, output, &mut blocks[0]);
    }

    /// Lote em paralelo (rayon), em blocos de linhas com buffers de trabalho reaproveitados entre
    /// chamadas. Mesmo resultado, bit a bit, que [`Mlp::forward_batch`] (cada linha é calculada
    /// por inteiro por um só fio, sempre na mesma ordem).
    ///
    /// # Pânico
    /// Se os tamanhos não forem múltiplos coerentes das entradas e saídas da rede.
    pub fn forward_batch_par(&self, input: &[f32], output: &mut [f32], scratch: &mut BatchScratch) {
        let rows = self.check_batch(input, output);
        scratch.prepare(self, rows, true);
        let block = scratch.block_rows;
        let BatchScratch {
            transposed, blocks, ..
        } = scratch;
        let transposed: &[f32] = transposed;
        let (ni, no) = (self.inputs(), self.outputs());
        output
            .par_chunks_mut(block * no)
            .zip(input.par_chunks(block * ni))
            .zip(blocks.par_iter_mut())
            .for_each(|((out, inp), s)| self.forward_rows_t(transposed, inp, out, s));
    }

    fn check_batch(&self, input: &[f32], output: &mut [f32]) -> usize {
        let (ni, no) = (self.inputs(), self.outputs());
        assert!(
            input.len().is_multiple_of(ni),
            "entrada do lote não é múltipla de {ni}"
        );
        let rows = input.len() / ni;
        assert_eq!(output.len(), rows * no, "saída do lote com tamanho errado");
        rows
    }

    /// Calcula várias linhas usando os pesos transpostos (`entradas × saídas` por camada): o laço
    /// interno percorre as saídas contíguas e vetoriza, mantendo a ordem da soma de cada saída.
    fn forward_rows_t(
        &self,
        transposed: &[f32],
        input: &[f32],
        output: &mut [f32],
        s: &mut Scratch,
    ) {
        let (ni, no) = (self.inputs(), self.outputs());
        let Scratch { a, b } = s;
        for (x, y) in input.chunks_exact(ni).zip(output.chunks_exact_mut(no)) {
            let (mut cur, mut next) = (a.as_mut_slice(), b.as_mut_slice());
            cur[..ni].copy_from_slice(x);
            let mut off = 0;
            for l in &self.shape.layers {
                let nw = l.inputs * l.outputs;
                let wt = &transposed[off..off + nw];
                let bias = &self.params[off + nw..off + nw + l.outputs];
                dense_axpy(
                    wt,
                    bias,
                    &cur[..l.inputs],
                    &mut next[..l.outputs],
                    l.activation,
                );
                std::mem::swap(&mut cur, &mut next);
                off += l.num_params();
            }
            y.copy_from_slice(&cur[..no]);
        }
    }
}

/// Distância RMS entre dois vetores de parâmetros do mesmo tamanho.
pub fn param_distance(a: &[f32], b: &[f32]) -> f32 {
    if a.is_empty() {
        return 0.0;
    }
    let s: f64 = a
        .iter()
        .zip(b)
        .map(|(x, y)| {
            let d = (*x - *y) as f64;
            d * d
        })
        .sum();
    (s / a.len() as f64).sqrt() as f32
}

#[inline]
fn dense_dot(w: &[f32], bias: &[f32], x: &[f32], y: &mut [f32], act: Activation) {
    let n = x.len();
    for (o, yo) in y.iter_mut().enumerate() {
        let row = &w[o * n..(o + 1) * n];
        let mut acc = 0.0f32;
        for (wi, xi) in row.iter().zip(x) {
            acc += wi * xi;
        }
        *yo = act.apply(acc + bias[o]);
    }
}

#[inline]
fn dense_axpy(wt: &[f32], bias: &[f32], x: &[f32], y: &mut [f32], act: Activation) {
    let no = y.len();
    y.fill(0.0);
    for (i, &xi) in x.iter().enumerate() {
        let col = &wt[i * no..(i + 1) * no];
        for (yo, wo) in y.iter_mut().zip(col) {
            *yo += wo * xi;
        }
    }
    for (yo, bo) in y.iter_mut().zip(bias) {
        *yo = act.apply(*yo + bo);
    }
}

/// Buffers de trabalho de um passo único (duas camadas de largura máxima).
#[derive(Clone, Debug, Default)]
pub struct Scratch {
    a: Vec<f32>,
    b: Vec<f32>,
}

impl Scratch {
    /// Buffers já no tamanho da rede.
    pub fn for_mlp(mlp: &Mlp) -> Self {
        let mut s = Self::default();
        s.ensure(mlp.max_width());
        s
    }

    fn ensure(&mut self, width: usize) {
        if self.a.len() < width {
            self.a.resize(width, 0.0);
            self.b.resize(width, 0.0);
        }
    }
}

/// Buffers de trabalho de um lote: pesos transpostos e um par de buffers por bloco de linhas.
/// Crescem só quando o lote ou a rede crescem; reaproveitados entre passos.
#[derive(Clone, Debug)]
pub struct BatchScratch {
    block_rows: usize,
    transposed: Vec<f32>,
    blocks: Vec<Scratch>,
}

impl Default for BatchScratch {
    fn default() -> Self {
        Self::new(64)
    }
}

impl BatchScratch {
    /// Buffers com blocos de `block_rows` linhas (mínimo 1) por tarefa paralela.
    pub fn new(block_rows: usize) -> Self {
        Self {
            block_rows: block_rows.max(1),
            transposed: Vec::new(),
            blocks: Vec::new(),
        }
    }

    /// Linhas por bloco.
    pub fn block_rows(&self) -> usize {
        self.block_rows
    }

    fn prepare(&mut self, mlp: &Mlp, rows: usize, parallel: bool) {
        // Pesos transpostos por camada: custo O(parâmetros), desprezível perto do lote.
        if self.transposed.len() != mlp.num_params() {
            self.transposed.resize(mlp.num_params(), 0.0);
        }
        let mut off = 0;
        for l in mlp.layers() {
            let nw = l.inputs * l.outputs;
            let w = &mlp.params[off..off + nw];
            let wt = &mut self.transposed[off..off + nw];
            for o in 0..l.outputs {
                for i in 0..l.inputs {
                    wt[i * l.outputs + o] = w[o * l.inputs + i];
                }
            }
            off += l.num_params();
        }
        let nblocks = if parallel {
            rows.div_ceil(self.block_rows).max(1)
        } else {
            1
        };
        if self.blocks.len() < nblocks {
            self.blocks.resize_with(nblocks, Scratch::default);
        }
        let width = mlp.max_width();
        for s in &mut self.blocks[..nblocks] {
            s.ensure(width);
        }
    }
}
