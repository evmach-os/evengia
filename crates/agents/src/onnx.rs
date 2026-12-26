//! Exportação e importação de políticas ([`Mlp`]) em ONNX.
//!
//! - [`export`] escreve um grafo `Gemm` (+ `Relu`/`Tanh`/`Sigmoid`) por camada, opset 13, IR 7,
//!   entrada `obs` com forma `[lote, entradas]` (lote dinâmico, `dim_param = "lote"`) e saída
//!   `acao` `[lote, saídas]`. Pesos em `raw_data` little-endian, `W` como `[saídas, entradas]` com
//!   `transB = 1` — o mesmo que o `torch.onnx.export` gera para `nn.Linear`.
//! - [`import`] lê MLPs em cadeia com `Gemm`, `MatMul` + `Add`, `Relu`, `Tanh`, `Sigmoid`,
//!   `Identity`, `Dropout` (inferência), `Flatten` (eixo 1), `Constant` e `Transpose` de constantes,
//!   com pesos em `raw_data`, `float_data` ou `double_data`, inicializadores listados ou não como
//!   entradas do grafo (como o exportador antigo do PyTorch faz).

use crate::policy::{Activation, Layer, Mlp, MlpError, MlpShape};
use prost::Message;
use std::collections::BTreeMap;
use std::path::Path;

/// Tipos gerados de `proto/onnx/onnx.proto` (subconjunto fiel do formato oficial).
#[allow(missing_docs, clippy::all)]
pub mod proto {
    include!(concat!(env!("OUT_DIR"), "/onnx.rs"));
}

use proto::{
    AttributeProto, GraphProto, ModelProto, NodeProto, OperatorSetIdProto, StringStringEntryProto,
    TensorProto, TensorShapeProto, TypeProto, ValueInfoProto, attribute_proto, tensor_proto,
    tensor_shape_proto, type_proto,
};

/// Versão do conjunto de operadores exportado.
pub const OPSET: i64 = 13;
/// Versão do formato (IR) exportado.
pub const IR_VERSION: i64 = 7;
/// Nome da entrada exportada.
pub const INPUT_NAME: &str = "obs";
/// Nome da saída exportada.
pub const OUTPUT_NAME: &str = "acao";

/// Erros de ONNX.
#[derive(Debug, thiserror::Error)]
pub enum OnnxError {
    /// Bytes que não são um `ModelProto`.
    #[error("arquivo ONNX inválido: {0}")]
    Decode(#[from] prost::DecodeError),
    /// Falha de leitura ou escrita.
    #[error("arquivo ONNX: {0}")]
    Io(#[from] std::io::Error),
    /// Estrutura válida, mas fora do que este importador entende.
    #[error("ONNX não suportado: {0}")]
    Unsupported(String),
    /// Estrutura inconsistente.
    #[error("ONNX inconsistente: {0}")]
    Invalid(String),
    /// A rede resultante é inválida.
    #[error(transparent)]
    Mlp(#[from] MlpError),
}

/// Opções de exportação.
#[derive(Clone, Debug, PartialEq)]
pub struct ExportOptions {
    /// Nome do produtor gravado no modelo.
    pub producer: String,
    /// Descrição gravada no modelo.
    pub doc: String,
    /// Metadados extras (chave → valor).
    pub metadata: BTreeMap<String, String>,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            producer: "evengia-agents".into(),
            doc: "Política exportada pela Evengia (MLP denso).".into(),
            metadata: BTreeMap::new(),
        }
    }
}

fn float_tensor(name: &str, dims: &[i64], data: &[f32]) -> TensorProto {
    let mut raw = Vec::with_capacity(data.len() * 4);
    for v in data {
        raw.extend_from_slice(&v.to_le_bytes());
    }
    TensorProto {
        dims: dims.to_vec(),
        data_type: tensor_proto::DataType::Float as i32,
        name: name.into(),
        raw_data: raw,
        ..Default::default()
    }
}

fn value_info(name: &str, dims: &[Option<i64>], batch_name: &str) -> ValueInfoProto {
    let dim = dims
        .iter()
        .map(|d| tensor_shape_proto::Dimension {
            value: Some(match d {
                Some(v) => tensor_shape_proto::dimension::Value::DimValue(*v),
                None => tensor_shape_proto::dimension::Value::DimParam(batch_name.into()),
            }),
            denotation: String::new(),
        })
        .collect();
    ValueInfoProto {
        name: name.into(),
        r#type: Some(TypeProto {
            value: Some(type_proto::Value::TensorType(type_proto::Tensor {
                elem_type: tensor_proto::DataType::Float as i32,
                shape: Some(TensorShapeProto { dim }),
            })),
            denotation: String::new(),
        }),
        ..Default::default()
    }
}

fn attr_int(name: &str, v: i64) -> AttributeProto {
    AttributeProto {
        name: name.into(),
        r#type: attribute_proto::AttributeType::Int as i32,
        i: v,
        ..Default::default()
    }
}

fn attr_float(name: &str, v: f32) -> AttributeProto {
    AttributeProto {
        name: name.into(),
        r#type: attribute_proto::AttributeType::Float as i32,
        f: v,
        ..Default::default()
    }
}

/// Monta o `ModelProto` de uma rede.
pub fn to_model(mlp: &Mlp, options: &ExportOptions) -> ModelProto {
    let mut nodes = Vec::new();
    let mut inits = Vec::new();
    let mut cur = INPUT_NAME.to_string();
    let n = mlp.layers().len();
    for (k, view) in mlp.layer_views().enumerate() {
        let l = view.layer;
        let last = k + 1 == n;
        let w = format!("camada{k}.peso");
        let b = format!("camada{k}.vies");
        inits.push(float_tensor(
            &w,
            &[l.outputs as i64, l.inputs as i64],
            view.weights,
        ));
        inits.push(float_tensor(&b, &[l.outputs as i64], view.bias));
        let lin = if last && l.activation == Activation::Linear {
            OUTPUT_NAME.to_string()
        } else {
            format!("camada{k}.linear")
        };
        nodes.push(NodeProto {
            input: vec![cur.clone(), w, b],
            output: vec![lin.clone()],
            name: format!("Gemm_{k}"),
            op_type: "Gemm".into(),
            attribute: vec![
                attr_float("alpha", 1.0),
                attr_float("beta", 1.0),
                attr_int("transB", 1),
            ],
            ..Default::default()
        });
        cur = lin;
        let op = match l.activation {
            Activation::Linear => None,
            Activation::Tanh => Some("Tanh"),
            Activation::Relu => Some("Relu"),
            Activation::Sigmoid => Some("Sigmoid"),
        };
        if let Some(op) = op {
            let out = if last {
                OUTPUT_NAME.to_string()
            } else {
                format!("camada{k}.saida")
            };
            nodes.push(NodeProto {
                input: vec![cur.clone()],
                output: vec![out.clone()],
                name: format!("{op}_{k}"),
                op_type: op.into(),
                ..Default::default()
            });
            cur = out;
        }
    }
    let mut metadata: Vec<StringStringEntryProto> = vec![
        StringStringEntryProto {
            key: "evengia.formato".into(),
            value: "mlp-v1".into(),
        },
        StringStringEntryProto {
            key: "evengia.ativacoes".into(),
            value: mlp
                .layers()
                .iter()
                .map(|l| l.activation.name())
                .collect::<Vec<_>>()
                .join(","),
        },
    ];
    metadata.extend(
        options
            .metadata
            .iter()
            .map(|(k, v)| StringStringEntryProto {
                key: k.clone(),
                value: v.clone(),
            }),
    );
    ModelProto {
        ir_version: IR_VERSION,
        opset_import: vec![OperatorSetIdProto {
            domain: String::new(),
            version: OPSET,
        }],
        producer_name: options.producer.clone(),
        producer_version: env!("CARGO_PKG_VERSION").into(),
        domain: "evengia".into(),
        model_version: 1,
        doc_string: options.doc.clone(),
        graph: Some(GraphProto {
            node: nodes,
            name: "politica".into(),
            initializer: inits,
            input: vec![value_info(
                INPUT_NAME,
                &[None, Some(mlp.inputs() as i64)],
                "lote",
            )],
            output: vec![value_info(
                OUTPUT_NAME,
                &[None, Some(mlp.outputs() as i64)],
                "lote",
            )],
            ..Default::default()
        }),
        metadata_props: metadata,
    }
}

/// Exporta a rede em bytes `.onnx`.
pub fn export(mlp: &Mlp) -> Vec<u8> {
    export_with(mlp, &ExportOptions::default())
}

/// Exporta com opções.
pub fn export_with(mlp: &Mlp, options: &ExportOptions) -> Vec<u8> {
    to_model(mlp, options).encode_to_vec()
}

/// Exporta para um arquivo.
pub fn save(mlp: &Mlp, path: &Path) -> Result<(), OnnxError> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, export(mlp))?;
    Ok(())
}

/// Lê um arquivo `.onnx`.
pub fn load(path: &Path) -> Result<Mlp, OnnxError> {
    import(&std::fs::read(path)?)
}

/// Tensor constante decodificado (f32, linha a linha).
#[derive(Clone, Debug, PartialEq)]
struct Const {
    dims: Vec<usize>,
    data: Vec<f32>,
}

impl Const {
    fn numel(&self) -> usize {
        self.dims.iter().product()
    }
}

fn decode_tensor(t: &TensorProto) -> Result<Const, OnnxError> {
    if t.data_location == tensor_proto::DataLocation::External as i32 || !t.external_data.is_empty()
    {
        return Err(OnnxError::Unsupported(format!(
            "o tensor \"{}\" está em arquivo externo",
            t.name
        )));
    }
    if t.dims.iter().any(|&d| d < 0) {
        return Err(OnnxError::Invalid(format!(
            "o tensor \"{}\" tem dimensão negativa",
            t.name
        )));
    }
    let dims: Vec<usize> = t.dims.iter().map(|&d| d as usize).collect();
    let numel: usize = dims.iter().product();
    let data: Vec<f32> = match tensor_proto::DataType::try_from(t.data_type) {
        Ok(tensor_proto::DataType::Float) => {
            if !t.raw_data.is_empty() {
                if t.raw_data.len() != numel * 4 {
                    return Err(OnnxError::Invalid(format!(
                        "o tensor \"{}\" tem {} bytes, a forma pede {}",
                        t.name,
                        t.raw_data.len(),
                        numel * 4
                    )));
                }
                t.raw_data
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|c| f32::from_le_bytes(*c))
                    .collect()
            } else {
                t.float_data.clone()
            }
        }
        Ok(tensor_proto::DataType::Double) => {
            if !t.raw_data.is_empty() {
                if t.raw_data.len() != numel * 8 {
                    return Err(OnnxError::Invalid(format!(
                        "o tensor \"{}\" tem {} bytes, a forma pede {}",
                        t.name,
                        t.raw_data.len(),
                        numel * 8
                    )));
                }
                t.raw_data
                    .as_chunks::<8>()
                    .0
                    .iter()
                    .map(|c| f64::from_le_bytes(*c) as f32)
                    .collect()
            } else {
                t.double_data.iter().map(|&v| v as f32).collect()
            }
        }
        _ => {
            return Err(OnnxError::Unsupported(format!(
                "o tensor \"{}\" tem tipo {} (só float e double)",
                t.name, t.data_type
            )));
        }
    };
    if data.len() != numel {
        return Err(OnnxError::Invalid(format!(
            "o tensor \"{}\" tem {} valores, a forma pede {numel}",
            t.name,
            data.len()
        )));
    }
    Ok(Const { dims, data })
}

fn attr<'a>(node: &'a NodeProto, name: &str) -> Option<&'a AttributeProto> {
    node.attribute.iter().find(|a| a.name == name)
}

fn attr_i(node: &NodeProto, name: &str, default: i64) -> i64 {
    attr(node, name).map(|a| a.i).unwrap_or(default)
}

fn attr_f(node: &NodeProto, name: &str, default: f32) -> f32 {
    attr(node, name).map(|a| a.f).unwrap_or(default)
}

fn transpose2(c: &Const) -> Result<Const, OnnxError> {
    if c.dims.len() != 2 {
        return Err(OnnxError::Unsupported(format!(
            "transposição de tensor com {} dimensões",
            c.dims.len()
        )));
    }
    let (r, k) = (c.dims[0], c.dims[1]);
    let mut out = vec![0.0; r * k];
    for i in 0..r {
        for j in 0..k {
            out[j * r + i] = c.data[i * k + j];
        }
    }
    Ok(Const {
        dims: vec![k, r],
        data: out,
    })
}

/// Viés `[saídas]`, `[1, saídas]`, escalar ou `[1]` (difundido) levado a `[saídas]`.
fn broadcast_bias(c: &Const, outputs: usize, what: &str) -> Result<Vec<f32>, OnnxError> {
    let n = c.numel();
    if n == outputs && c.dims.iter().filter(|&&d| d != 1).count() <= 1 {
        Ok(c.data.clone())
    } else if n == 1 {
        Ok(vec![c.data[0]; outputs])
    } else {
        Err(OnnxError::Unsupported(format!(
            "{what} com forma {:?} para {outputs} saídas",
            c.dims
        )))
    }
}

/// Camada em montagem.
struct Pending {
    inputs: usize,
    outputs: usize,
    weights: Vec<f32>,
    bias: Vec<f32>,
    activation: Activation,
    /// Ainda aceita `Add` (viés) e ativação.
    open: bool,
}

/// Importa uma rede de bytes `.onnx` (ver o módulo para os operadores aceitos).
pub fn import(bytes: &[u8]) -> Result<Mlp, OnnxError> {
    let model = ModelProto::decode(bytes)?;
    from_model(&model)
}

/// Importa a rede e os metadados do modelo (`metadata_props`, chave → valor).
pub fn import_with_metadata(bytes: &[u8]) -> Result<(Mlp, BTreeMap<String, String>), OnnxError> {
    let model = ModelProto::decode(bytes)?;
    let meta = model
        .metadata_props
        .iter()
        .map(|e| (e.key.clone(), e.value.clone()))
        .collect();
    Ok((from_model(&model)?, meta))
}

/// Importa de um `ModelProto` já decodificado.
pub fn from_model(model: &ModelProto) -> Result<Mlp, OnnxError> {
    let graph = model
        .graph
        .as_ref()
        .ok_or_else(|| OnnxError::Invalid("modelo sem grafo".into()))?;
    for op in &model.opset_import {
        if !(op.domain.is_empty() || op.domain == "ai.onnx") {
            continue;
        }
        if op.version < 7 {
            return Err(OnnxError::Unsupported(format!(
                "opset {} (o mínimo aceito é 7)",
                op.version
            )));
        }
    }
    let mut consts: BTreeMap<String, Const> = BTreeMap::new();
    for t in &graph.initializer {
        consts.insert(t.name.clone(), decode_tensor(t)?);
    }
    let real_inputs: Vec<&ValueInfoProto> = graph
        .input
        .iter()
        .filter(|i| !consts.contains_key(&i.name))
        .collect();
    if real_inputs.len() != 1 {
        return Err(OnnxError::Unsupported(format!(
            "o grafo tem {} entradas (só uma é aceita)",
            real_inputs.len()
        )));
    }
    let input = real_inputs[0];
    let declared_inputs = declared_last_dim(input)?;
    if graph.output.len() != 1 {
        return Err(OnnxError::Unsupported(format!(
            "o grafo tem {} saídas (só uma é aceita)",
            graph.output.len()
        )));
    }
    let mut cur = input.name.clone();
    let mut layers: Vec<Pending> = Vec::new();
    let need_data = |node: &NodeProto, cur: &str| -> Result<(), OnnxError> {
        match node.input.first() {
            Some(x) if x == cur => Ok(()),
            _ => Err(OnnxError::Unsupported(format!(
                "o nó \"{}\" ({}) não está na cadeia principal (entrada {:?}, esperada \"{cur}\")",
                node.name, node.op_type, node.input
            ))),
        }
    };
    let out_of = |node: &NodeProto| -> Result<String, OnnxError> {
        node.output
            .first()
            .cloned()
            .ok_or_else(|| OnnxError::Invalid(format!("o nó \"{}\" não tem saída", node.name)))
    };
    for node in &graph.node {
        if !(node.domain.is_empty() || node.domain == "ai.onnx") {
            return Err(OnnxError::Unsupported(format!(
                "domínio de operador \"{}\"",
                node.domain
            )));
        }
        let all_const = !node.input.is_empty()
            && node
                .input
                .iter()
                .filter(|i| !i.is_empty())
                .all(|i| consts.contains_key(i));
        match node.op_type.as_str() {
            "Constant" => {
                let a = attr(node, "value").ok_or_else(|| {
                    OnnxError::Unsupported(format!(
                        "Constant \"{}\" sem o atributo value",
                        node.name
                    ))
                })?;
                let t = a.t.as_ref().ok_or_else(|| {
                    OnnxError::Invalid(format!("Constant \"{}\" sem tensor", node.name))
                })?;
                consts.insert(out_of(node)?, decode_tensor(t)?);
            }
            "Identity" | "Dropout" | "Flatten" if all_const => {
                let c = consts[&node.input[0]].clone();
                consts.insert(out_of(node)?, c);
            }
            "Transpose" if all_const => {
                let c = &consts[&node.input[0]];
                if let Some(p) = attr(node, "perm")
                    && !p.ints.is_empty()
                    && p.ints != [1, 0]
                {
                    return Err(OnnxError::Unsupported(format!(
                        "Transpose com perm {:?}",
                        p.ints
                    )));
                }
                let t = transpose2(c)?;
                consts.insert(out_of(node)?, t);
            }
            "Identity" | "Dropout" => {
                need_data(node, &cur)?;
                cur = out_of(node)?;
            }
            "Flatten" => {
                need_data(node, &cur)?;
                let axis = attr_i(node, "axis", 1);
                if axis != 1 && axis != -1 {
                    return Err(OnnxError::Unsupported(format!("Flatten com eixo {axis}")));
                }
                cur = out_of(node)?;
            }
            "Gemm" => {
                need_data(node, &cur)?;
                if attr_i(node, "transA", 0) != 0 {
                    return Err(OnnxError::Unsupported("Gemm com transA = 1".into()));
                }
                let b_name = node.input.get(1).ok_or_else(|| {
                    OnnxError::Invalid(format!("Gemm \"{}\" sem a entrada B", node.name))
                })?;
                let b = consts.get(b_name).ok_or_else(|| {
                    OnnxError::Unsupported(format!("Gemm com B não constante (\"{b_name}\")"))
                })?;
                if b.dims.len() != 2 {
                    return Err(OnnxError::Unsupported(format!(
                        "Gemm com B de forma {:?}",
                        b.dims
                    )));
                }
                // W fica como [saídas, entradas].
                let w = if attr_i(node, "transB", 0) != 0 {
                    b.clone()
                } else {
                    transpose2(b)?
                };
                let (outputs, inputs) = (w.dims[0], w.dims[1]);
                let alpha = attr_f(node, "alpha", 1.0);
                let beta = attr_f(node, "beta", 1.0);
                let weights: Vec<f32> = w.data.iter().map(|v| v * alpha).collect();
                let bias = match node.input.get(2).filter(|s| !s.is_empty()) {
                    Some(c_name) => {
                        let c = consts.get(c_name).ok_or_else(|| {
                            OnnxError::Unsupported(format!(
                                "Gemm com C não constante (\"{c_name}\")"
                            ))
                        })?;
                        broadcast_bias(c, outputs, "viés do Gemm")?
                            .into_iter()
                            .map(|v| v * beta)
                            .collect()
                    }
                    None => vec![0.0; outputs],
                };
                close_last(&mut layers);
                layers.push(Pending {
                    inputs,
                    outputs,
                    weights,
                    bias,
                    activation: Activation::Linear,
                    open: true,
                });
                cur = out_of(node)?;
            }
            "MatMul" => {
                need_data(node, &cur)?;
                let b_name = node.input.get(1).ok_or_else(|| {
                    OnnxError::Invalid(format!("MatMul \"{}\" sem a segunda entrada", node.name))
                })?;
                let b = consts.get(b_name).ok_or_else(|| {
                    OnnxError::Unsupported(format!("MatMul com B não constante (\"{b_name}\")"))
                })?;
                if b.dims.len() != 2 {
                    return Err(OnnxError::Unsupported(format!(
                        "MatMul com B de forma {:?}",
                        b.dims
                    )));
                }
                // B é [entradas, saídas]; W = Bᵀ.
                let w = transpose2(b)?;
                close_last(&mut layers);
                layers.push(Pending {
                    inputs: w.dims[1],
                    outputs: w.dims[0],
                    weights: w.data,
                    bias: vec![0.0; w.dims[0]],
                    activation: Activation::Linear,
                    open: true,
                });
                cur = out_of(node)?;
            }
            "Add" => {
                if node.input.len() != 2 {
                    return Err(OnnxError::Invalid(format!(
                        "Add \"{}\" com {} entradas",
                        node.name,
                        node.input.len()
                    )));
                }
                let other = if node.input[0] == cur {
                    &node.input[1]
                } else if node.input[1] == cur {
                    &node.input[0]
                } else {
                    return Err(OnnxError::Unsupported(format!(
                        "Add \"{}\" fora da cadeia principal",
                        node.name
                    )));
                };
                let c = consts.get(other).ok_or_else(|| {
                    OnnxError::Unsupported(format!("Add com termo não constante (\"{other}\")"))
                })?;
                let last = layers
                    .last_mut()
                    .filter(|l| l.open && l.activation == Activation::Linear)
                    .ok_or_else(|| {
                        OnnxError::Unsupported(format!(
                            "Add \"{}\" sem camada linear antes",
                            node.name
                        ))
                    })?;
                let b = broadcast_bias(c, last.outputs, "termo do Add")?;
                for (x, y) in last.bias.iter_mut().zip(b) {
                    *x += y;
                }
                cur = out_of(node)?;
            }
            "Relu" | "Tanh" | "Sigmoid" => {
                need_data(node, &cur)?;
                let act = match node.op_type.as_str() {
                    "Relu" => Activation::Relu,
                    "Tanh" => Activation::Tanh,
                    _ => Activation::Sigmoid,
                };
                let last = layers
                    .last_mut()
                    .filter(|l| l.open && l.activation == Activation::Linear)
                    .ok_or_else(|| {
                        OnnxError::Unsupported(format!(
                            "ativação {} sem camada linear antes",
                            node.op_type
                        ))
                    })?;
                last.activation = act;
                last.open = false;
                cur = out_of(node)?;
            }
            other => {
                return Err(OnnxError::Unsupported(format!(
                    "operador {other} (nó \"{}\")",
                    node.name
                )));
            }
        }
    }
    if graph.output[0].name != cur {
        return Err(OnnxError::Unsupported(format!(
            "a saída \"{}\" não é o fim da cadeia (\"{cur}\")",
            graph.output[0].name
        )));
    }
    if layers.is_empty() {
        return Err(OnnxError::Unsupported("nenhuma camada densa".into()));
    }
    if let Some(n) = declared_inputs
        && n != layers[0].inputs
    {
        return Err(OnnxError::Invalid(format!(
            "a entrada declara {n} valores e a primeira camada espera {}",
            layers[0].inputs
        )));
    }
    let shape = MlpShape::from_layers(
        layers
            .iter()
            .map(|l| Layer {
                inputs: l.inputs,
                outputs: l.outputs,
                activation: l.activation,
            })
            .collect(),
    )?;
    let mut params = Vec::with_capacity(shape.num_params());
    for l in &layers {
        params.extend_from_slice(&l.weights);
        params.extend_from_slice(&l.bias);
    }
    Ok(Mlp::from_params(shape, params)?)
}

fn close_last(layers: &mut [Pending]) {
    if let Some(l) = layers.last_mut() {
        l.open = false;
    }
}

/// Última dimensão declarada da entrada (se numérica); confere o tipo float.
fn declared_last_dim(input: &ValueInfoProto) -> Result<Option<usize>, OnnxError> {
    let Some(TypeProto {
        value: Some(type_proto::Value::TensorType(t)),
        ..
    }) = &input.r#type
    else {
        return Ok(None);
    };
    if t.elem_type != tensor_proto::DataType::Float as i32 {
        return Err(OnnxError::Unsupported(format!(
            "entrada \"{}\" com tipo {} (só float)",
            input.name, t.elem_type
        )));
    }
    let Some(shape) = &t.shape else {
        return Ok(None);
    };
    if shape.dim.len() > 2 {
        return Err(OnnxError::Unsupported(format!(
            "entrada \"{}\" com {} dimensões (aceitas: [lote, entradas])",
            input.name,
            shape.dim.len()
        )));
    }
    Ok(shape.dim.last().and_then(|d| match d.value {
        Some(tensor_shape_proto::dimension::Value::DimValue(v)) if v > 0 => Some(v as usize),
        _ => None,
    }))
}
