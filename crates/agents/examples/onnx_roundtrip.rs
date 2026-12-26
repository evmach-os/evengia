//! ONNX de ida e volta: exporta uma política, grava em `target/a-ai/`, reimporta e compara as
//! saídas; depois monta à mão um grafo no formato que o `torch.onnx.export` gera (pesos como
//! entradas do grafo, `MatMul` + `Add` com o peso transposto por um `Transpose`, `Flatten`,
//! `Identity`, `Constant`, lote simbólico) e confere que o importador o lê igual.
//!
//! `cargo run -p agents --example onnx_roundtrip`

use agents::onnx::proto::{
    AttributeProto, GraphProto, ModelProto, NodeProto, OperatorSetIdProto, TensorProto,
    TensorShapeProto, TypeProto, ValueInfoProto, attribute_proto, tensor_proto, tensor_shape_proto,
    type_proto,
};
use agents::{Activation, Mlp, MlpShape};
use prost::Message;
use sim_core::DetRng;
use std::path::PathBuf;

/// Pasta de saída: a do build (`target/a-ai`), três níveis acima do executável
/// (`target/a-ai/<perfil>/examples/`).
fn pasta_saida() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|e| e.parent()?.parent()?.parent().map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/a-ai"))
}

fn erro_max(a: &Mlp, b: &Mlp, rng: &mut DetRng) -> f32 {
    let mut e = 0.0f32;
    for _ in 0..256 {
        let x: Vec<f32> = (0..a.inputs()).map(|_| rng.range_f32(-3.0, 3.0)).collect();
        let ya = a.forward_vec(&x);
        let yb = b.forward_vec(&x);
        for (p, q) in ya.iter().zip(&yb) {
            e = e.max((p - q).abs());
        }
    }
    e
}

fn tensor(name: &str, dims: &[i64], data: &[f32], raw: bool) -> TensorProto {
    let mut t = TensorProto {
        dims: dims.to_vec(),
        data_type: tensor_proto::DataType::Float as i32,
        name: name.into(),
        ..Default::default()
    };
    if raw {
        t.raw_data = data.iter().flat_map(|v| v.to_le_bytes()).collect();
    } else {
        t.float_data = data.to_vec();
    }
    t
}

fn info(name: &str, dims: &[tensor_shape_proto::dimension::Value]) -> ValueInfoProto {
    ValueInfoProto {
        name: name.into(),
        r#type: Some(TypeProto {
            value: Some(type_proto::Value::TensorType(type_proto::Tensor {
                elem_type: tensor_proto::DataType::Float as i32,
                shape: Some(TensorShapeProto {
                    dim: dims
                        .iter()
                        .map(|d| tensor_shape_proto::Dimension {
                            value: Some(d.clone()),
                            denotation: String::new(),
                        })
                        .collect(),
                }),
            })),
            denotation: String::new(),
        }),
        ..Default::default()
    }
}

fn node(op: &str, inputs: &[&str], output: &str, attrs: Vec<AttributeProto>) -> NodeProto {
    NodeProto {
        input: inputs.iter().map(|s| s.to_string()).collect(),
        output: vec![output.into()],
        name: format!("/{op}_{output}"),
        op_type: op.into(),
        attribute: attrs,
        ..Default::default()
    }
}

fn int_attr(name: &str, v: i64) -> AttributeProto {
    AttributeProto {
        name: name.into(),
        r#type: attribute_proto::AttributeType::Int as i32,
        i: v,
        ..Default::default()
    }
}

/// Grafo no estilo do PyTorch para `Linear(5,8) → ReLU → Linear(8,8) → Tanh → Linear(8,3)`.
fn modelo_estilo_torch(referencia: &Mlp) -> ModelProto {
    let v: Vec<_> = referencia.layer_views().collect();
    let (w0, b0) = (v[0].weights, v[0].bias);
    let (w1, b1) = (v[1].weights, v[1].bias);
    let (w2, b2) = (v[2].weights, v[2].bias);
    // Camada 1 vira MatMul + Add, com o peso [saídas, entradas] transposto por um nó Transpose.
    use tensor_shape_proto::dimension::Value as D;
    let inits = vec![
        tensor("fc0.weight", &[8, 5], w0, true),
        tensor("fc0.bias", &[8], b0, true),
        tensor("fc1.weight", &[8, 8], w1, false),
        tensor("fc1.bias", &[1, 8], b1, true),
        tensor("fc2.weight", &[3, 8], w2, true),
        tensor("fc2.bias", &[3], b2, true),
    ];
    let constante = AttributeProto {
        name: "value".into(),
        r#type: attribute_proto::AttributeType::Tensor as i32,
        t: Some(tensor("", &[3], b2, true)),
        ..Default::default()
    };
    let nodes = vec![
        node(
            "Flatten",
            &["input"],
            "/Flatten_output_0",
            vec![int_attr("axis", 1)],
        ),
        node(
            "Gemm",
            &["/Flatten_output_0", "fc0.weight", "fc0.bias"],
            "/fc0/Gemm_output_0",
            vec![int_attr("transB", 1)],
        ),
        node("Relu", &["/fc0/Gemm_output_0"], "/Relu_output_0", vec![]),
        node("Transpose", &["fc1.weight"], "fc1.weight_T", vec![]),
        node(
            "MatMul",
            &["/Relu_output_0", "fc1.weight_T"],
            "/fc1/MatMul_output_0",
            vec![],
        ),
        node(
            "Add",
            &["fc1.bias", "/fc1/MatMul_output_0"],
            "/fc1/Add_output_0",
            vec![],
        ),
        node("Tanh", &["/fc1/Add_output_0"], "/Tanh_output_0", vec![]),
        node("Constant", &[], "/Constant_output_0", vec![constante]),
        node(
            "Gemm",
            &["/Tanh_output_0", "fc2.weight", "/Constant_output_0"],
            "/fc2/Gemm_output_0",
            vec![int_attr("transB", 1)],
        ),
        node("Identity", &["/fc2/Gemm_output_0"], "output", vec![]),
    ];
    // O exportador antigo lista os pesos também como entradas do grafo.
    let mut inputs = vec![info(
        "input",
        &[D::DimParam("batch_size".into()), D::DimValue(5)],
    )];
    inputs.extend(inits.iter().map(|t| {
        info(
            &t.name,
            &t.dims.iter().map(|&d| D::DimValue(d)).collect::<Vec<_>>(),
        )
    }));
    ModelProto {
        ir_version: 8,
        opset_import: vec![OperatorSetIdProto {
            domain: String::new(),
            version: 17,
        }],
        producer_name: "pytorch".into(),
        producer_version: "2.5.0".into(),
        graph: Some(GraphProto {
            node: nodes,
            name: "main_graph".into(),
            initializer: inits,
            input: inputs,
            output: vec![info(
                "output",
                &[D::DimParam("batch_size".into()), D::DimValue(3)],
            )],
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut rng = DetRng::new(31);
    let pasta = pasta_saida();
    std::fs::create_dir_all(&pasta)?;

    // 1) Ida e volta de uma política com as quatro ativações.
    let politica = Mlp::random(
        MlpShape::new(
            &[12, 64, 64, 32, 4],
            &[
                Activation::Tanh,
                Activation::Relu,
                Activation::Linear,
                Activation::Sigmoid,
            ],
        )?,
        &mut rng,
    );
    let bytes = agents::onnx::export(&politica);
    let arquivo = pasta.join("politica.onnx");
    std::fs::write(&arquivo, &bytes)?;
    let volta = agents::onnx::load(&arquivo)?;
    let modelo = ModelProto::decode(bytes.as_slice())?;
    let grafo = modelo.graph.as_ref().ok_or("sem grafo")?;
    println!(
        "exportado {} ({} bytes): IR {}, opset {}, {} nós [{}]",
        arquivo.display(),
        bytes.len(),
        modelo.ir_version,
        modelo.opset_import[0].version,
        grafo.node.len(),
        grafo
            .node
            .iter()
            .map(|n| n.op_type.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    );
    println!(
        "reimportado: forma {:?}, parâmetros idênticos: {}, erro máximo das saídas: {:.3e}",
        volta.shape().sizes(),
        volta.params() == politica.params(),
        erro_max(&politica, &volta, &mut rng)
    );

    // 2) Grafo no estilo do PyTorch.
    let referencia = Mlp::random(
        MlpShape::new(
            &[5, 8, 8, 3],
            &[Activation::Relu, Activation::Tanh, Activation::Linear],
        )?,
        &mut rng,
    );
    let torch = modelo_estilo_torch(&referencia).encode_to_vec();
    let arquivo_torch = pasta.join("estilo_torch.onnx");
    std::fs::write(&arquivo_torch, &torch)?;
    let lida = agents::onnx::import(&torch)?;
    println!(
        "estilo PyTorch ({} bytes, Flatten/Gemm/Relu/Transpose/MatMul/Add/Tanh/Constant/Identity): \
         forma {:?}, ativações {:?}, erro máximo: {:.3e}",
        torch.len(),
        lida.shape().sizes(),
        lida.layers()
            .iter()
            .map(|l| l.activation.name())
            .collect::<Vec<_>>(),
        erro_max(&referencia, &lida, &mut rng)
    );

    // 3) Um operador fora do suportado gera erro claro (sem pânico).
    let mut ruim = modelo_estilo_torch(&referencia);
    if let Some(g) = ruim.graph.as_mut() {
        g.node[2].op_type = "LeakyRelu".into();
    }
    match agents::onnx::import(&ruim.encode_to_vec()) {
        Ok(_) => println!("operador desconhecido aceito (inesperado)"),
        Err(e) => println!("operador não suportado → erro: {e}"),
    }
    match agents::onnx::import(b"isto nao e onnx") {
        Ok(_) => println!("lixo aceito (inesperado)"),
        Err(e) => println!("bytes inválidos → erro: {e}"),
    }
    Ok(())
}
