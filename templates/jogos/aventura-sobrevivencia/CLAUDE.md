# Ilha do Sinal — aventura de sobrevivência (modelo de jogo da Evengia)

Uma ilha, três noites e um navio. Coleta, fome, sede e frio, bancada, construção, loja, ondas de saqueadores e o sinal
que encerra o jogo. Leia `ROTEIRO.md` antes de mexer.

- Tudo o que é regra está em `cenas/ilha.scene.ron`; o que se repete no cenário e o que se constrói, em `prefabs/`.
- Telas em `ui/` (título, cena inicial, moeda e cores só em `ui/tema.ui.ron`), scripts em `scripts/`, controles em
  `controles.ron`.
- RON padrão, sem extensões: `Modelo((...))` e `Some((...))` levam parênteses duplos. Ids sem acento e sem `/`.
- Mudou custo, posição ou horário? Confira `testes/vencer.partida.ron`: ela joga a ilha inteira.
- Textos e comentários em português do Brasil.

O `.mcp.json` registra o servidor `evengia` (`evengia-mcp --projeto .`): ele conversa com o editor aberto ou abre a
engine sem janela, e tudo o que muda entra no desfazer com o autor `claude`.

## Validação

```
evengia validar
```

No repositório da engine, `cargo run -p exemplos-verif --release --example verificar_projetos` valida o projeto e joga
as partidas de `testes/`.
