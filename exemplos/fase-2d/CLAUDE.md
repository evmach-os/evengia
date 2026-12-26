# Enseada do Farol — projeto Evengia (exemplo da Fase 6, modo 2D)

Fase 2D completa da engine Evengia (0.1.0): vista lateral no plano `z = 0`, com interface,
música e falas. A jogadora (Lia, entidade `jogador`) atravessa um poço de água funda e um fosso
de lava para resgatar a Nina no farol. Tudo o que o projeto precisa está nesta pasta.

## O que a fase usa

| Recurso | Onde |
| --- | --- |
| Plataformas (colisores estáticos), poço de água (partículas líquidas), lava a 1300 °C, fogueira acesa por ponto de ignição, brisa do mar | `cenas/enseada.scene.ron`, entidades |
| NPC com diálogo e opções, falas com áudio sintetizado | `game.dialogos`, `audio/falas/*.wav` |
| Objetivos com dependências (conversar → tábua → ponte → chave + ponte da lava → resgate → barco) e um opcional (conchas) | `game.objetivos` |
| Vitória (Nina no barco) e derrota (três quedas, ou a maré em 10 min) | `game.vitoria`, `game.derrota` |
| Checkpoints depois do poço e da lava (volta ao snapshot do mundo) | `game.checkpoints`, `game.respawn` |
| Roteiro de abertura (câmera 2D lateral, falas, animação, expressão) e roteiro final | `game.roteiros` |
| Máquina de estados da maré | `game.maquinas` |
| Música por regra (exploração/perigo; vitória e derrota na saída) | `game.musica`, `audio/musica.rules.ron` |
| Prefab com regra própria (concha coletável) | `prefabs/concha.prefab.ron` |
| UI: menu, HUD, pausa, opções (volumes e controles), inventário, diálogo, vitória, derrota, aviso de checkpoint | `ui/*.ui.ron` |
| Controles globais e ação extra da fase (`chamar`, Q / RB) | `controles.ron`, `game.acoes_extras` |
| Script C# (a Nina segue a Lia e atende ao "chamar") | `scripts/NinaSegue.cs` |

## Servidor MCP

O `.mcp.json` registra o servidor `evengia` (comando `evengia-mcp --projeto .`, transporte stdio).
Ele conversa com o editor aberto ou abre a engine sem janela. Use as ferramentas do servidor para
ler e mudar a cena, rodar a simulação, tirar screenshots e validar; toda mudança feita pelo MCP
entra no desfazer do editor com o autor `claude`.

## Regras para editar este projeto

- Cenas, prefabs, telas, controles e regras de música são texto RON: edite e valide.
- Ids de entidade são únicos e sem `/` (o `/` separa instância de prefab e entidade:
  `concha2/concha`). Condições usam a linguagem de condições (`has('jogador', 'chave')`,
  `water_depth('poco') > 0.5`, `objective('ponte') == 'done'`...).
- Estados de música válidos: `exploracao`, `perigo`, `combate`, `vitoria`, `derrota` (os de
  `audio/musica.rules.ron`). Falas citam arquivos em `audio/falas/`.
- Em 2D tudo fica em `z = 0`; `andar` é o eixo (x = direita). A Lia, o Tomé e a Nina
  são personagens híbridos (`Modelo` com `personagem` e `animacao`): origem nos pés, gravidade, pulo e
  colisão. Barracão, farol, barco, árvores, morros, mar e a frente do chão são só visuais (`assets/cenario/`),
  feitos por `templates/ferramentas/cenario_enseada.py` no repositório da engine; quem colide são as caixas do gerador.
- O Tomé e a Nina não colidem com personagens (`fisica.colide_com` sem a camada 2): em 2D ninguém dá a
  volta, e eles fechariam o caminho.
- Pular é Espaço, W, seta para cima e botão sul. W e seta para cima não podem voltar para `andar`: correndo,
  virariam diagonal e tirariam velocidade. Trecho novo tem de caber no pulo de 1,1 m de altura (5 m correndo,
  3 m andando) ou ter outro caminho. Quem salta o poço ou a lava também cumpre o objetivo.
- A tábua e a ponte ficam rentes ao chão, encaixadas num degrau de 0,2 m em cada beira. Pousadas por cima, a
  Lia batia no topo ao andar e as jogava a metros dali.
- A queda no poço e na lava é pela gravidade; os gatilhos ficam abaixo da beira e só falam e matam.
- "Progresso salvo" aparece pela variável `aviso_salvo` (máquina de mesmo nome): telas `Sobreposicao` ficam
  sempre abertas no jogo, então o que é passageiro precisa de `visivel`.
- Todos os caminhos são relativos a esta pasta; nada fora dela. Não mexa em `.evengia/`.

## Validação

```
evengia validar
```

ou, no repositório da engine, `cargo run -p exemplos-verif --release --example verificar_projetos -- fase-2d`
(valida tudo e joga a fase até a vitória e até a derrota, sem janela).
