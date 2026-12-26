# A Represa — quebra-cabeça com partículas (modelo de jogo da Evengia)

Cinco salas em duas fases, em terceira pessoa. Cada porta depende do que a simulação faz: massa de água, massa de
areia, gelo derretido, lava solidificada e água desviada. Leia `ROTEIRO.md` antes de mexer.

- Regras, geometria e textos: `cenas/fase1.scene.ron` e `cenas/fase2.scene.ron`. Menu: `cenas/menu.scene.ron`.
- Telas em `ui/` (título, cena inicial e cores só em `ui/tema.ui.ron`), scripts em `scripts/`, controles em `controles.ron`.
- RON padrão, sem extensões: `Modelo((...))` e `Some((...))` levam parênteses duplos. Ids sem acento e sem `/`.
- Mudou uma massa, um volume ou uma posição? Refaça a conta da seção "Contas" do roteiro e ajuste a partida da fase.
- Textos e comentários em português do Brasil.

O `.mcp.json` registra o servidor `evengia` (`evengia-mcp --projeto .`): ele conversa com o editor aberto ou abre a
engine sem janela, e tudo o que muda entra no desfazer com o autor `claude`.

## Validação

```
evengia validar
```

No repositório da engine, `cargo run -p exemplos-verif --release --example verificar_projetos` valida o projeto e joga
as partidas de `testes/`.
