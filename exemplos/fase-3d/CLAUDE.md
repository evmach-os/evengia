# Vale da Nascente — projeto Evengia (exemplo da Fase 6, modo 3D)

Fase 3D completa da engine Evengia (0.1.0): o Bento (personagem híbrido)
junta três sementes dos dois lados de um córrego e planta no viveiro da Iara antes da cheia. Tudo
o que o projeto precisa está nesta pasta.

## O que a fase usa

| Recurso | Onde |
| --- | --- |
| Terreno gerado (ruído, com solo de terra solta na região do viveiro), leito escavado (`leitos` do terreno) com córrego, vau e remanso cheios pelo gerador `agua` (tipo `lago`), nascente, chuva na cabeceira, árvores geradas | `cenas/vale.scene.ron`, entidades |
| Jogador e companheira como personagens híbridos (`Modelo` com `personagem` e `animacao`, glTF em `assets/pessoas/`, gerados por `templates/ferramentas/gente`): cápsula com gravidade, pulo, degrau e nado, e clipes pelo papel (`parado`, `andar`, `correr`...) | entidades `bento`, `iara` |
| Diálogo com opções e falas com áudio sintetizado | `game.dialogos`, `audio/falas/*.wav` |
| Objetivos com dependências (conversar → sementes → plantar) e um opcional oculto | `game.objetivos` |
| Vitória (plantar e estar no viveiro) e derrota (três afogamentos no remanso, ou a cheia em 8 min) | `game.vitoria`, `game.derrota` |
| Checkpoint na margem leste; save pelo runtime (pausa → "Salvar jogo", F5/F9) | `game.checkpoints`, `ui/pausa.ui.ron` |
| Roteiro de abertura (câmera fixa olhando a Iara → terceira pessoa, falas, animação, expressão) e roteiro final | `game.roteiros` |
| Três câmeras na mesma cena: terceira pessoa (`cam_3p`), cabeça do Bento (`cam_cabeca`) e fixa olhando o Bento (`cam_remanso`). O jogo fica em terceira pessoa; só a abertura e o final trocam para `cam_iara` | entidades `cam_*`, `game.gatilhos` |
| Afogamento: gatilho `cabeca`, que segue o Bento, e máquinas `folego` e `redemoinho` | `game.gatilhos`, `game.maquinas` |
| Máquina de estados da cheia; música por regra (exploração/perigo; vitória e derrota na saída) | `game.maquinas`, `game.musica`, `audio/musica.rules.ron` |
| UI: menu, HUD, pausa (salvar/carregar), opções (volumes e controles), inventário, diálogo, vitória, derrota, aviso de checkpoint | `ui/*.ui.ron` |
| Controles globais e ação extra da fase (`assobiar`, Q / RB) | `controles.ron`, `game.acoes_extras` |
| Script C# (a Iara acompanha o Bento pela navegação e atende ao assobio) | `scripts/IaraAcompanha.cs` |

## Servidor MCP

O `.mcp.json` registra o servidor `evengia` (comando `evengia-mcp --projeto .`, transporte stdio).
Ele conversa com o editor aberto ou abre a engine sem janela. Toda mudança feita pelo MCP entra
no desfazer do editor com o autor `claude`.

## Regras para editar este projeto

- Cenas, telas, controles e regras de música são texto RON: edite e valide.
- O Bento anda por `andar` e `correr`, ou pela ação de navegação `andar_ate` (parâmetro `destino` ou
  `alvo`), que calcula o caminho pelo terreno e evita água funda. A posição dele, usada por
  interações e gatilhos, fica nos pés.
- A água parada fica em y = 0,75. Para mudar uma profundidade, mude o `y` do ponto em `leitos` (é o fundo) e
  confira com o verificador: vau raso, córrego até a cintura, remanso acima da cabeça.
- Não troque a câmera no córrego nem perto do remanso.
- Estados de música válidos: `exploracao`, `perigo`, `combate`, `vitoria`, `derrota`.
- Para reposicionar marcadores sobre o terreno, consulte a altura do chão (no repositório da
  engine: `cargo run -p exemplos-verif --release --example sondar_terreno -- exemplos/fase-3d`).
- Todos os caminhos são relativos a esta pasta; nada fora dela. Não mexa em `.evengia/`.

## Validação

```
evengia validar
```

ou, no repositório da engine, `cargo run -p exemplos-verif --release --example verificar_projetos -- fase-3d`
(valida tudo, joga a fase até a vitória e até a derrota sem janela e confere save e câmeras).
