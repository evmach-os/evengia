# Como contribuir com a Evengia

Correções, exemplos, documentação e relatos de problema são bem-vindos. Para algo grande, abra antes uma
[issue](https://github.com/evmach-os/evengia/issues/new/choose) para combinarmos o caminho.

## Preparar

Windows 11, Rust estável (MSVC) e .NET SDK 10. Os detalhes e os comandos de cada parte estão em
[docs/COMO-RODAR.md](docs/COMO-RODAR.md).

```powershell
cargo build --workspace --all-targets
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
dotnet build scripting/Evengia.Scripting.sln -warnaserror
dotnet format scripting/Evengia.Scripting.sln --verify-no-changes
cargo test --workspace        # precisa do C# compilado
```

Alguns testes pedem placa de vídeo ou o Blender e ficam de fora por padrão. A CI não tem placa: os que jogam numa janela só rodam
no seu computador. Diga no pull request o que você conseguiu rodar.

## Regras do código

- As dependências entre crates só apontam para baixo ([docs/CONTRACTS.md](docs/CONTRACTS.md) §1).
- **A simulação é determinística:** sem relógio do sistema, sem ordem de `HashMap` no resultado, sorteio só com `sim_core::DetRng`.
- Dependência nova só com licença permissiva: nada de GPL, LGPL ou AGPL. Depois de mudar dependências, rode
  `python tools/portatil/licencas.py`.
- Nunca envie chaves, dados pessoais, pesos de modelos nem arquivos de jogos de terceiros.
- Textos, comentários e documentação em português do Brasil.

## Pull request

Um assunto por pull request, com o motivo e o que foi testado. Mudança visual leva imagem de antes e depois. Aceite o
[acordo de contribuição](CLA.md) e siga o [código de conduta](CODE_OF_CONDUCT.md). Falhas de segurança vão por
[SECURITY.md](SECURITY.md).

A Evengia tem [licença própria](LICENCA.md), com taxa no uso comercial acima de um limite. Contribuir não dá direito a parte dela.
