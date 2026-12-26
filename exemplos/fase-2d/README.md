# Enseada do Farol (fase 2D)

Entrega da Fase 6 no modo 2D: "uma fase 2D montada do início ao fim, com interface, música e
falas". A Lia chega ao acampamento do barqueiro Tomé ao entardecer: a Nina ficou presa no farol.
Entre os dois há um poço de água funda (água de verdade, em partículas) e um fosso de lava; a
fogueira do acampamento é fogo de verdade. Os personagens são modelos com animação, com gravidade e
colisão; as pontes, a água e a lava são partículas. Meta: 60 fps.

## Jogar

```
evengia-runtime --projeto exemplos/fase-2d
```

| Ação | Teclado | Controle |
| --- | --- | --- |
| andar | A/D, setas | alavanca esquerda |
| pular (também durante as falas) | Espaço, W ou seta para cima | A (sul) |
| correr | Shift esquerdo | L3 |
| interagir (pegar, falar, usar, abrir) | E | X (oeste) |
| chamar a Nina (ação extra da fase) | Q | RB |
| inventário / pausa | I / Esc | Select / Start |

As teclas aparecem no canto da tela até a Lia passar do poço, e sempre na pausa. Numa conversa com alguém,
Espaço (e A no controle) continua ou escolhe a resposta; fora dela, sempre pula.

Caminho: fale com o Tomé → pegue a tábua no barracão → cubra o poço com ela (na beira) → pegue a
chave → puxe a alavanca da ponte sobre a lava (o poço e a lava também dá para saltar correndo) → abra o farol → chame a Nina → leve-a ao barco.
Opcional: as três conchas. Cair no poço ou na lava mata (volta ao último checkpoint); três quedas,
ou a maré em 10 minutos, é derrota.

## Arquivos

`cenas/enseada.scene.ron` (cena e regras, comentada), `prefabs/concha.prefab.ron`,
`ui/*.ui.ron` (menu, HUD, pausa, opções, inventário, diálogo, vitória, derrota, aviso),
`audio/` (música, falas e sons de interface sintetizados), `controles.ron`,
`scripts/NinaSegue.cs`.

## Verificar sem janela

```
cargo run -p exemplos-verif --release --example verificar_projetos -- fase-2d
```

Valida tudo, aperta cada tecla de pular pelo mapa de controles, salta o poço correndo e joga duas partidas pelas ações nomeadas: uma até a vitória (com uma queda
proposital na lava para conferir a volta ao checkpoint) e outra até a derrota (três quedas).
