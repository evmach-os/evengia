//! Gera o código Rust dos contratos gRPC com `tonic-prost-build` (servidor e cliente):
//!
//! - `proto/evengia/v1/engine.proto` e `gameplay.proto` — a API da engine e a do jogo;
//! - `proto/modbridge/v1/common.proto` + `control.proto` — o Control API do ModBridge, servido
//!   pelo adaptador nativo (cópias exatas do repositório `modbridge`).
//!
//! O `protoc` vem do `protoc-bin-vendored`: nada precisa estar instalado.

use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let manifesto = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR")?);
    let raiz = manifesto
        .parent()
        .and_then(|p| p.parent())
        .ok_or("pasta do workspace não encontrada")?
        .to_path_buf();
    let protos = raiz.join("proto");
    let engine = protos.join("evengia").join("v1").join("engine.proto");
    let jogabilidade = protos.join("evengia").join("v1").join("gameplay.proto");
    let comum = protos.join("modbridge").join("v1").join("common.proto");
    let controle = protos.join("modbridge").join("v1").join("control.proto");
    for p in [&engine, &jogabilidade, &comum, &controle] {
        println!("cargo:rerun-if-changed={}", p.display());
    }
    println!("cargo:rerun-if-changed=build.rs");
    let protoc = protoc_bin_vendored::protoc_bin_path()?;

    let descritor = PathBuf::from(std::env::var("OUT_DIR")?).join("evengia.bin");
    let mut config = prost_build::Config::new();
    config.protoc_executable(&protoc);
    tonic_prost_build::configure()
        .build_server(true)
        .build_client(true)
        .build_transport(true)
        .file_descriptor_set_path(descritor)
        .compile_with_config(
            config,
            &[engine, jogabilidade],
            std::slice::from_ref(&protos),
        )?;

    let mut config = prost_build::Config::new();
    config.protoc_executable(&protoc);
    tonic_prost_build::configure()
        .build_server(true)
        .build_client(true)
        .build_transport(true)
        .compile_with_config(config, &[comum, controle], &[protos])?;
    Ok(())
}
