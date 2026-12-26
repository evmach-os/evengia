# Evengia — instruções para o Claude Code neste repositório

Engine de simulação "invertida" em Rust: o centro é uma simulação de materiais, corpos e clima
(partículas + restrições, solver XPBD na CPU e na GPU), e o jogo é uma camada em cima. Scripts de
jogo em C# com hot reload, IA e eras, servidor MCP próprio.

- Contratos entre módulos, formatos, portas e convenções: `docs/CONTRACTS.md` (leia antes de mexer).
- Workspace Rust em `crates/`; host de scripts C# em `scripting/`; contratos gRPC em `proto/`.
- Dependências entre crates só apontam para baixo (tabela em `docs/CONTRACTS.md` §1). Versões
  externas só no `[workspace.dependencies]` da raiz.
- Validação obrigatória de toda mudança: `cargo build --workspace --all-targets`,
  `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
  `dotnet build scripting/Evengia.Scripting.sln -warnaserror` e
  `dotnet format scripting/Evengia.Scripting.sln --verify-no-changes`.
- Determinismo: sem `HashMap` com ordem que afete o resultado, sem relógio do sistema na
  simulação, sorteios só com `sim_core::DetRng`.
- Comentários, documentação, logs e textos de interface em português do Brasil.
- Licença própria (`LICENCA.md`). Dependência nova só com licença permissiva: nada de GPL, LGPL ou AGPL. Nada da NVIDIA nos crates.
- Projetos ligados, opcionais: [ModBridge](https://github.com/evmach-os/modbridge) e
  [motor-llm](https://github.com/evmach-os/motor-llm).
