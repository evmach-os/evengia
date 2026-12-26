# Roteiro para estender o jogo

Guia para uma IA (ou pessoa) mudar este modelo sem quebrar a corrida.

## Como o jogo funciona

1. `cenas/menu.scene.ron` é o fundo do menu. "Correr" abre a cena de `cena_inicial` do tema.
2. A cena da pista abre, a corrida larga sozinha depois de 3 s (`automatica` é o padrão) e a engine cuida
   de contagem, pontos de volta em ordem, voltas, tempos, posições e pilotos rivais.
3. Vitória e derrota são condições em `game.vitoria` e `game.derrota`. `saida.proxima` diz qual cena o
   botão "Continuar" da tela de vitória abre; sem ela, volta ao menu.
4. Salvar é pelo menu de pausa ou F5 (F9 carrega). Não há checkpoint de propósito: "Correr de novo" na
   derrota voltaria a um ponto da corrida que já estava perdida.

## Mapa dos arquivos

| Arquivo | O que é | Editar à mão? |
| --- | --- | --- |
| `ferramentas/pistas.py` | cantos, largura, voltas, pontos, rivais, cores, atoleiro e medidas do carro | sim |
| `ferramentas/gerar_pistas.py` | faz as peças e troca os trechos gerados das cenas | só para peças novas |
| `ferramentas/conferir_pistas.py` | estimativa de tempos e de folga até a mureta | não |
| `cenas/pista1.scene.ron`, `pista2.scene.ron` | luz, câmeras, sons, regras; e os trechos gerados | fora dos trechos |
| `controles.ron` | teclado e controle | sim |
| `scripts/SomDoCarro.cs` | tom do motor e som das batidas | sim |
| `scripts/PainelDoCarro.cs` | velocímetro, aviso de preso, troca de câmera, acelerador na largada | sim |
| `ui/*.ui.ron` | telas; título, cores e cena inicial em `tema.ui.ron` | sim |
| `testes/*.partida.ron` | partidas automáticas: uma vence e uma perde em cada pista | sim |
| `assets/carro_*.glb` | carros, de `templates/ferramentas/gerar_modelos.py` da engine | não |
| `assets/morador.glb`, `torcedor.glb`, `torcedora.glb`, `assets/tex/` | público, de `templates/ferramentas/gente` da engine | não |

Trechos gerados: `chao`, `pista`, `cenario`, `carros`, `corrida` e `atoleiro`.

## Receitas

### Nova pista

1. Copie uma entrada de `PISTAS` em `ferramentas/pistas.py` com outro nome. Mude `cena`, `corrida` (id
   novo) e `cantos`. Os cantos vão na ordem da corrida; a pista fecha sozinha.
2. Rode `python ferramentas/gerar_pistas.py --conferir <nome>` até ninguém bater nem deixar de terminar.
   Raio de 22 m ou mais, largura de 14 m e um ponto a cada 15 m funcionam com este carro.
3. Ajuste `limite_s`: folga de 30% ou mais sobre o rival mais lento.
4. Copie `cenas/pista1.scene.ron` para o arquivo novo. Troque o id da corrida em todas as condições (em
   `pista1` ele aparece como `gp_lago`), o `nome`, a `descricao`, o `seed` e o `bounds`, que precisa
   cobrir a pista mais 60 m de cada lado. O número de voltas aparece nas condições `race_lap` das regras
   `volta_completa` (total) e `ultima_volta` (total menos 1) e na música `combate`.
5. Rode a ferramenta sem `--conferir` para escrever as peças.
6. Encadeie: `saida.proxima: Some("cenas/pista3.scene.ron")` na vitória da pista anterior.
7. Ponha o id da corrida em `s_corridas` de `scripts/PainelDoCarro.cs`. Se quiser, um botão no menu:
   `Botao((id: "jogar_pista3", texto: "...", acao: IniciarJogo("cenas/pista3.scene.ron")))`.
8. Crie `testes/pista3_vencer.partida.ron` e `testes/pista3_perder.partida.ron`.

### Atoleiro em outra pista

Acrescente `"atoleiro"` à pista (veja `barranco`), com o centro numa reta paralela a X ou Z e longe de
curva e da largada. Na cena, copie o gatilho `atoleiro` com as linhas `// <gerado:atoleiro>` dentro. A
ferramenta abre a vala, faz as rampas, enche de lama e escreve o gatilho. Partículas ≈ (plano ÷ 2 raio) ×
(largura ÷ 2 raio) × camadas; fique abaixo de 3.000. Só cabe um por pista.

O material precisa **escoar** (`lama` com umidade acima de 0,42, ou `agua`). Areia seca vira apoio sólido
para o mundo rígido: um monte dela funciona como parede.

### Placa de turbo

Em `ferramentas/pistas.py`, `turbos` lista metros depois da largada e desvio para a direita; `TURBO` diz raio,
aceleração e duração. Rode `gerar_pistas.py`. Ponha longe das curvas: o turbo passa da velocidade máxima do motor.

### Mudar o carro

Os números estão em `CARRO`, valem para os quatro carros e são os mesmos do conferidor. Se mudar
`velocidade_max`, mude também `VelocidadeMaxima` em `scripts/SomDoCarro.cs`. Mantenha:

- `arraste × forca_freio < forca_motor` no atoleiro, senão o carro para na lama e não sai;
- o fundo do colisor (`centro.y - meia.y`) acima de 0,3 m, senão ele raspa nas rampas;
- `roda_y` = altura do nó da roda + metade de `suspensao`, senão a roda aparece fora do lugar.

Para um carro com números próprios, faça `bloco_carros` ler um dicionário por carro.

### Carro com outro modelo

GLB com frente em +Z (padrão glTF; o importador vira para -Z), origem no chão e nós `roda_fe`, `roda_fd`, `roda_te`, `roda_td` com o pivô no
centro da roda. Ponha em `assets/` e cite o nome (sem `.glb`) em `adversarios`, ou em `grade()` para o
jogador. Meça os nós e atualize `CARRO`.

### Rival

Uma linha em `adversarios`: `(id, modelo, habilidade, desvio)`.

- Habilidade de 0,1 a 1: 0,4 é fácil, 0,7 acompanha um jogador bom, 1 é o limite do carro.
- Desvio é a faixa em que ele corre, em metros (positivo = direita). Deixe 2 m entre rivais e evite 0,
  que é a faixa do piloto automático dos testes. Acima de 3 m por dentro da curva ele tende a bater.
- Um id novo também entra na regra `ligar_motores` das cenas e em `s_motores` de `SomDoCarro.cs`.

### Som e música

Declare em `game.sons` com `sintese` (`motor`, `bipe`, `largada`, `acerto`, `coleta`, `vitoria`,
`derrota`, `explosao`...) ou `arquivos: ["audio/x.wav"]`. Toque com o efeito `TocarSom(som: "id")`; com
`entidade`, sai dela. Um som com `repetir: true` só para com `PararSom` da mesma entidade.

A música muda pelas regras de `game.musica`, e os estados são `exploracao`, `perigo`, `combate`,
`vitoria` e `derrota`. Sem arquivo, a engine sintetiza a trilha. Para usar arquivos, crie
`audio/musica.rules.ron` (formato em `docs/FORMATOS.md` da engine).

### Tela

- Título, subtítulo, cores e cena inicial: só `ui/tema.ui.ron`.
- HUD: os textos leem `corrida.*` (`posicao`, `volta`, `voltas`, `tempo`, `melhor_volta`, `chegada`,
  `contagem`, `terminou`) e variáveis do jogo como `var.nome`.
- Dado novo no HUD: `ctx.Vars.Set("nome", valor)` num script e `${var.nome}` na tela.
- Tela nova: um arquivo em `ui/`, aberta por `AbrirTela("id")` num botão ou `MostrarTela(tela: "id")`.

### Mudar a regra de vitória

As condições usam `race_position(entidade, corrida)`, `race_lap` (voltas completas), `race_finished` e
`race_time` (s desde a largada). O limite de tempo é o evento `race.timeout`. Vitória e derrota têm de
cobrir todos os casos em que o jogador termina, senão a corrida acaba sem resultado.

## Cenário

O bloco entre `==== cenário: início ====` e `==== cenário: fim ====` de cada cena, os modelos de
`assets/cenario/` e o chão pintado saem de código, na engine:

- `templates/ferramentas/kit_cenario.py`: as peças (uma função por peça) e a paleta `CORES`;
- `templates/ferramentas/chao_pintado.py`: manchas, trilhas e lajes do chão;
- `templates/ferramentas/vestir_cenas.py`: uma função por cena, que espalha as peças.

`python templates/ferramentas/vestir_cenas.py corrida` refaz tudo sem mexer em ids, posições nem colisões das
caixas do jogo. O bloco é reescrito: acrescente à mão fora dele. Para trocar a arte, basta mudar o
`caminho` do modelo e manter `fisica`.

## Limites e armadilhas

- **Frente do carro.** Modelos, veículos, pilotos e câmeras usam -Z. Para olhar na direção `d`, o giro em
  Y é `atan2(-d.x, -d.z)`; é o que `de_frente()` faz no gerador.
- **Ordem dos pontos.** O ponto 0 é a largada e a chegada. Um ponto só conta depois do anterior. O volume
  cobre a largura da pista e fica de -1 m a 4 m de altura; a origem do carro anda perto de 0 m.
- **Nível de detalhe.** `configuracoes.lod` em `projeto.evengia.ron` mantém a pista toda ativa. Com o
  padrão, os rivais longe do jogador congelam. Pista com mais de 300 m entre dois pontos pede raio maior.
- **Colisão custa.** Só o chão e as muretas têm `fisica`. Asfalto, zebras, pórticos, árvores e público são
  desenho; um pórtico com colisor faria "voltar à pista" pôr o carro em cima dele.
- **O asfalto fica 4 cm acima do chão** e é só visual: as rodas afundam esses 4 cm nele.
- **Regra sem `uma_vez: false`** dispara uma vez só.
- **Scripts continuam vivos** entre uma cena e outra: recomece o estado em `race.countdown`.
- **O conferidor é plano**: não vê suspensão, rampa, lama de verdade nem batida entre carros. Depois dele,
  rode as partidas de `testes/`.

## Conferir

1. `python ferramentas/gerar_pistas.py` termina sem "ATENÇÃO". Depois dele, na engine, rode
   `python templates/ferramentas/vestir_cenas.py corrida`: é ele que põe árvores, arquibancada e serra.
2. `evengia validate` sem erros.
3. As quatro partidas de `testes/` dão o fim esperado.
4. Jogue uma volta: câmera atrás do carro, contagem, motor mudando de tom, lama segurando.
