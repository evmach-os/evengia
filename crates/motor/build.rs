//! Gera o código de `proto/motorllm/v1/motorllm.proto`. O servidor gerado só serve aos motores
//! simulados dos testes e exemplos. O `protoc` vem do `protoc-bin-vendored`.

use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let manifesto = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR")?);
    let raiz = manifesto
        .parent()
        .and_then(|p| p.parent())
        .ok_or("pasta do workspace não encontrada")?;
    let pasta = raiz.join("proto").join("motorllm").join("v1");
    let arquivo = pasta.join("motorllm.proto");
    println!("cargo:rerun-if-changed={}", arquivo.display());
    println!("cargo:rerun-if-changed=build.rs");
    let mut config = prost_build::Config::new();
    config.protoc_executable(protoc_bin_vendored::protoc_bin_path()?);
    tonic_prost_build::configure()
        .build_server(true)
        .generate_default_stubs(true)
        .build_client(true)
        .build_transport(true)
        .compile_with_config(config, &[arquivo], &[pasta])?;
    Ok(())
}
