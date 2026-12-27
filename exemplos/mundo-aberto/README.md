# Mundo aberto (16 km²)

Um mundo de 4 × 4 km do gerador de mundo da engine (relevo por regiões de 500 m, rios, lagos,
estradas, vilas e cidades com os prefabs `casa`, `mercado`, `acampamento`, `ponte` e
`encontro_inimigos` citados pelo nome, vegetação e rochas) salvo como cena autoral, mais uma camada
de jogo escrita por cima: um viajante (personagem híbrido com animação, o jogador e foco dos níveis de detalhe) que
precisa levar uma carta até o assentamento mais distante (vitória ao chegar; derrota se passar de
30 minutos de jogo), aldeões nas praças dos assentamentos e a rotina deles pela hora do dia.

## Gerar a cena

A cena (`cenas/mundo.scene.ron`, alguns MB de texto) é gerada no repositório da engine:

```
cargo run -p exemplos-verif --release --example gerar_mundo_aberto            # grava a cena
cargo run -p exemplos-verif --release --example gerar_mundo_aberto -- --contar # só conta as entidades
```

As casas, o mercado, o acampamento e as pontes são montagens de peças reais (tijolos, tábuas,
telhas, ligantes) com 20 a 40 mil partículas cada; por isso a população é baixa (2 assentamentos,
22 casas), as árvores de partículas são poucas e jovens, há poucas rochas e a água usa partículas espaçadas (montado
inteiro, o mundo teria cerca de 570 mil partículas; ao abrir, só o que fica perto do viajante é
construído — ver "Níveis de detalhe" abaixo). Também dá para gerar outra com
`evengia mundo --seed S` (e editar à mão: regenerar uma região preserva o que foi editado).

## Mata

As cerca de 75 mil árvores são de cenário e cabem numa entidade só, `mata` (gerador `mata`, em
`docs/FORMATOS.md`): saem da semente, do relevo e da água, em grupos e clareiras, com carvalho embaixo, bétula perto da
água e pinheiro no alto, e rareiam onde o chão se inclina. Contornam casas, estradas, pontes e água; o meio
das vilas fica livre (`livres`). Para mudar a quantidade, `densidade`. As árvores de partículas do gerador de mundo
continuam na cena.

## Rio

No trecho da ponte de `r_2_5` (`r_2_5.ponte_002`) o rio tem água de verdade: em volta do jogador, 18 m dele são
simulados e correm a 1 m/s; o resto é desenhado. O que cai ali boia, molha, apaga e é levado. O tamanho do trecho
é o `janela` de `r_2_5.rio_19_0`, e a finura da água, o `espacamento`: são os dois números que decidem o custo. O
leito dali foi afundado na cena, para o barranco segurar a água; gerar o mundo de novo desfaz esse ajuste.

## Rodar

```
evengia-runtime --projeto exemplos/mundo-aberto
cargo run -p exemplos-verif --release --example verificar_projetos -- mundo-aberto
```

Perto do viajante as regiões ficam ativas (partículas), a média distância reduzidas, longe
agregadas (números por região) e muito longe em disco (`.evengia/regioes/`); na viagem, as
regiões do caminho voltam do disco e as de trás vão. Os aldeões são personagens híbridos: longe, o
corpo rígido deles fica suspenso. O relógio do mundo corre a 600× (10 minutos por segundo): de dia
eles dão voltas pela praça (`inimigos` só com patrulha) e à noite se recolhem (`ciclo`).

Meta: 60 fps. Tempos de abertura e de passo na versão 2: a medir (fase 11).

## Níveis de detalhe (`configuracoes.lod` do `projeto.evengia.ron`)

Regiões de 8 m: ativas (física completa) até 4 m do viajante, reduzidas até 32 m, agregadas além
disso e em disco além de 64 m (voltam da memória a menos de 48 m).

- **O mundo nasce no nível certo.** Ao abrir, as entidades com partículas (construções, árvores,
  rochas, água) das regiões que não seriam ativas ficam *adormecidas*: estão na lista de
  entidades, com definição e posição, mas sem partículas; contam como regiões "em disco" (o
  conteúdo delas é o próprio arquivo da cena). O terreno (64 mapas de alturas de 504 m) é sempre
  construído.
- **Streaming incremental.** Cada passo sobe no máximo 2 regiões de nível (as mais perto do
  viajante primeiro; uma região adormecida é construída como na abertura), desce no máximo 16 e
  lê ou grava no máximo 16 regiões no disco; o resto fica para o passo seguinte.
- **Reduzido barato.** Nas regiões reduzidas, construções e árvores paradas ficam congeladas fora
  de qualquer `Sim` (não custam passo e voltam idênticas quando a região fica ativa de novo); só o
  material solto e os corpos que se mexem continuam simulados lá, num `Sim` próprio a cada 4
  passos. O desenho inclui as regiões reduzidas e as construções, árvores e rochas fora da área ativa.
- Material solto que chega a regiões longe e nunca visitadas (a chuva do clima) vai direto para o
  agregado, sem acordar a região.

O custo do passo com uma construção ativa cresce com as partículas dela; as que ficam paradas dormem e
deixam de custar.

Para conferir: `cargo run -p exemplos-verif --release --example sondar_construcoes --
mundo-aberto vila_0_casa_00 40 20` (mostra o chão de verdade, a borda estendida, os níveis de
detalhe por passo e o custo de cada fase do passo).
