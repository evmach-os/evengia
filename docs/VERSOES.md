# Versões

**A tag é a versão.** Ninguém edita número em arquivo antes de lançar: o `0.1.0` do `Cargo.toml` só identifica o que é compilado
fora da CI. O processo é o mesmo do [motor-llm](https://github.com/evmach-os/motor-llm/blob/main/docs/VERSOES.md) e do
[ModBridge](https://github.com/evmach-os/modbridge/blob/main/docs/VERSOES.md).

## Lançar

Com a `main` pronta:

```powershell
git tag v0.2.0
git push origin v0.2.0
```

A CI ([versao.yml](../.github/workflows/versao.yml)) roda os testes, compila com essa versão e publica a release com:

- `Evengia-0.2.0-windows-x64.zip`: a engine portátil, com exemplos, modelos, documentação e licenças;
- `SHA256SUMS.txt`: para conferir o download;
- as notas, montadas com os PRs desde a versão anterior.

Se um teste ou a compilação falhar, nada é publicado.

- **Formato:** `v1.2.3`. Com sufixo (`v1.2.3-beta.1`), sai marcada como pré-lançamento.
- **Só administrador** cria, muda ou apaga tags `v*`, e a tag precisa estar num commit da `main`.
- **Ensaiar sem publicar:** Actions › Versão › Run workflow. O pacote fica nos arquivos da execução.

## Onde a versão aparece

A CI passa o número na variável `EVENGIA_VERSAO`, lida ao compilar por `world::ENGINE_VERSION`. Dali ele vai para os programas, o
editor, os projetos criados, os jogos exportados e o nome do pacote. A versão dos formatos de arquivo é outra e continua no código.
