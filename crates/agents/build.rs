//! Gera o código de `proto/onnx/onnx.proto` (subconjunto do formato ONNX) com `prost-build`. O
//! `protoc` vem do `protoc-bin-vendored`: nada precisa estar instalado na máquina.

use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let manifesto = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR")?);
    let raiz = manifesto
        .parent()
        .and_then(|p| p.parent())
        .ok_or("pasta do workspace não encontrada")?
        .to_path_buf();
    let protoc = protoc_bin_vendored::protoc_bin_path()?;

    // ONNX
    let pasta_onnx = raiz.join("proto").join("onnx");
    let arquivo_onnx = pasta_onnx.join("onnx.proto");
    println!("cargo:rerun-if-changed={}", arquivo_onnx.display());
    let mut config = prost_build::Config::new();
    config.protoc_executable(&protoc);
    config.compile_protos(&[&arquivo_onnx], &[&pasta_onnx])?;

    println!("cargo:rerun-if-changed=build.rs");
    Ok(())
}
