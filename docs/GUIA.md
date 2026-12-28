# Evengia — Guia do usuário

Como fazer as coisas na Evengia, do projeto vazio a uma fase com interface, música, falas, IA e
mundo aberto. Cada seção aponta para os arquivos de exemplo em `exemplos/` (projetos completos que
abrem, validam e rodam) e para a referência detalhada:
[FORMATOS.md](FORMATOS.md) (todos os formatos e campos), [COMO-RODAR.md](COMO-RODAR.md)
(compilar, executáveis, variáveis de ambiente), [ARQUITETURA.md](ARQUITETURA.md) (como a engine
funciona por dentro), [MCP.md](MCP.md) (Claude Code) e [IA.md](IA.md) (motor-llm, estúdio, agentes e treino).

**Primeira vez?** Vá direto à [§23](#23-criar-um-jogo): criar um jogo pelo chat, por um modelo pronto ou à mão.

> O editor, o runtime, a CLI `evengia` e o servidor MCP existem. O que ainda não está completo
> vem marcado como **alpha** (existe, em estágio inicial), **beta** (funciona, em refinamento) ou
> **pendente** (ainda não existe), com o que falta. O que é novo na versão 2 (entidades híbridas, chat,
> geração por IA, Blender, exportação) está em **beta**: escrito, com testes, e ainda não executado de
> ponta a ponta. Onde caberia um número medido, lê-se `a medir (fase 11)`.

## Sumário

1. [A ideia](#1-a-ideia)
2. [Projetos](#2-projetos)
3. [Editor e compositor](#3-editor-e-compositor)
4. [Cenas](#4-cenas)
5. [Materiais e transições](#5-materiais-e-transições)
6. [Geradores e importação (Blender, MPFB, OpenSim)](#6-geradores-e-importação)
7. [Corpos e animação](#7-corpos-e-animação)
8. [Clima, água, fogo e eras](#8-clima-água-fogo-e-eras)
9. [Regras de jogo e condições](#9-regras-de-jogo-e-condições)
10. [Câmeras](#10-câmeras)
11. [Interface (UI)](#11-interface-ui)
12. [Áudio: sons, música e falas](#12-áudio-sons-música-e-falas)
13. [Controles](#13-controles)
14. [Scripts C# com recarga a quente](#14-scripts-c-com-recarga-a-quente)
15. [Salvamento, checkpoints, replays e voltar no tempo](#15-salvamento-checkpoints-replays-e-voltar-no-tempo)
16. [IA e treino](#16-ia-e-treino)
17. [Teste automático de fases e construção por IA](#17-teste-automático-de-fases-e-construção-por-ia)
18. [Mundo aberto](#18-mundo-aberto)
19. [Projeto portátil](#19-projeto-portátil)
20. [Claude Code, Codex e Grok pelo MCP](#20-claude-code-codex-e-grok-pelo-mcp)
21. [ModBridge](#21-modbridge)
22. [Os projetos de exemplo](#22-os-projetos-de-exemplo)
23. [Criar um jogo](#23-criar-um-jogo)
24. [Importar modelos e editar no Blender](#24-importar-modelos-e-editar-no-blender)
25. [Gasto, modo autônomo e licenças](#25-gasto-modo-autônomo-e-licenças)
26. [Qualidade gráfica e placa de vídeo](#26-qualidade-gráfica-e-placa-de-vídeo)
27. [Exportar o jogo](#27-exportar-o-jogo)

---

## 1. A ideia

A Evengia é uma engine "invertida": o centro é uma simulação de materiais, corpos e clima
(partículas e restrições resolvidas por XPBD, na CPU ou na GPU), e o jogo é uma camada por cima.
Uma árvore é feita de partículas de casca, cerne e folha; um corpo tem ossos, músculos de Hill e
carne; a água escoa, a terra encharca e vira lama, a madeira pega fogo, vira brasa e solta
fumaça que o vento leva. As regras do jogo **leem e mudam** esse mundo pelos mesmos caminhos que a
IA, os scripts e o Claude usam — nada mexe nas partículas por fora.

Consequência prática: muita coisa que em outra engine seria programada caso a caso aqui sai da
simulação. A cena `exemplos/vale-v1` não tem regra de jogo nenhuma, e mesmo assim o capim pega
fogo, a frente avança com o vento, a chuva apaga e o rio corre.

Um jogo inteiro de partículas custa caro. Por isso o mundo é **híbrido**: personagens, veículos,
objetos e cenário podem ser modelos comuns (malha, textura, animação) sobre física rígida, e só o que
interessa — água, areia, fogo, construções que quebram — é de partículas. Os dois lados se tocam: a
caixa boia, o personagem é empurrado pela correnteza, o carro atola na lama.

| Use | Para |
| --- | --- |
| `Modelo`, `Sprite` | personagens, inimigos, veículos, objetos, cenário |
| partículas (`Gerador`, `Asset`, `Sdf`) | o que escoa, queima, derrete, quebra ou é o próprio desafio |
| `Corpo` | corpo simulado por músculos, para pesquisa e treino; não como personagem de jogo (§7) |
| `Emissor` | fumaça, faísca e magia só visuais |

## 2. Projetos

Um projeto é uma pasta com `projeto.evengia.ron` (o manifesto) e as pastas `cenas/`, `prefabs/`,
`materiais/`, `regras/`, `assets/`, `ui/`, `audio/`, `scripts/`, mais `controles.ron`,
`.mcp.json` e `CLAUDE.md` ([FORMATOS.md §15](FORMATOS.md#15-pastas-de-um-projeto)). Todos os
caminhos são relativos à pasta; `.evengia/` guarda o que a engine gera (caches, saves, snapshots,
replays, eras, regiões em disco) e fica fora do git e do pacote.

- **Criar**: `evengia novo <pasta> [--nome N]`, ou pelo editor, que também parte de um modelo de jogo
  ([§23](#23-criar-um-jogo)). O projeto básico vem de `templates/projeto/`: cenas 2D e 3D de exemplo,
  prefabs de casa, ponte, mercado, acampamento e encontro de inimigos, telas de UI, `.mcp.json` e
  `CLAUDE.md`.
- **Abrir**: `evengia abrir [pasta]`, `evengia-editor --projeto <pasta>`,
  `evengia-runtime --projeto <pasta>`. Ao abrir, a engine compara as versões (engine e formatos)
  e avisa; `evengia abrir --migrar` reescreve arquivos antigos no formato atual, com cópia
  ([FORMATOS.md §2](FORMATOS.md#migrações)).
- **Validar**: `evengia validar [caminhos...] [--scripts] [--json] [--estrito]` confere sintaxe e esquema de
  todos os RON (cenas, prefabs, materiais, UI, corpos, geradores, regras de transição e de
  música), ids únicos, caminhos existentes, parâmetros de prefab, câmeras e materiais, e a
  linguagem de condições, com `arquivo:linha:coluna`. Recursos citados pelo jogo que faltam
  (áudio de fala, clipe de animação, expressão facial, estado e faixa de música) saem como avisos
  `jogo-recurso` na posição do nome citado
  ([FORMATOS.md §1](FORMATOS.md#1-convenções-do-ron)). Valide antes de dar uma mudança por pronta. (O apelido `evengia validate` também funciona.)

## 3. Editor e compositor

`evengia-editor [--projeto P] [--cena C]` abre o compositor sobre o mesmo núcleo da engine: o
mundo roda de verdade dentro do editor, com **tocar**, **pausar**, **avançar quadro a quadro** e
**voltar no tempo** (anel de snapshots: por padrão 120 snapshots a cada 30 passos ≈ 1 min a 60 Hz).

- Viewport com gizmos de mover, girar e escalar; hierarquia de entidades; inspetor de
  propriedades (qualquer campo por caminho, como `kind.params.altura`); painéis de ambiente
  (hora, estação, clima, vento), câmeras, jogo (gatilhos, objetivos, roteiros...), linha do
  tempo e eras, histórico, logs, problemas, replays, scripts, teste de fase, construção por IA, o
  **chat** com o agente que cria jogos e o painel do Claude. Modelos, sprites, emissores e luzes têm
  inspetor próprio.
- **Tocar** roda o jogo dentro do viewport, com HUD, som, teclado, mouse e controle; parar volta à cena
  editada. **Jogar em janela** abre o jogo de verdade (menus, scripts C#, saves, troca de fase) e mostra
  erros e desempenho dele.
- Arraste modelos (GLB, glTF, FBX, OBJ, `.blend`) e PNG para a janela: vão para `assets/` e entram na
  cena no ponto do cursor.
- Cada alteração é uma operação de cena (`world::edit::SceneOp`) com inversa: desfazer e refazer
  valem também no mundo vivo, e o histórico guarda o autor (`user`, `claude`, `script`,
  `ai-builder`). Edições de arquivo feitas pela IA entram no mesmo desfazer.
- Visualizações de depuração: temperatura, umidade, tensão, vento e níveis de detalhe; a tecla P
  alterna o desenho entre malhas e partículas. A aba Linha do tempo escolhe o ritmo (adaptativo
  ou fixo).
- Ferramentas externas: o editor detecta Blender, MPFB, OpenSim e Claude Code instalados
  (opcionais) e registra o MCP no Claude Code (`claude mcp add --scope user evengia -- ...`).
- O Claude entra pelo servidor MCP HTTP embutido (127.0.0.1:47961) e as mudanças dele caem no
  mesmo desfazer.

Sem o editor, tudo isso está disponível pela API (`api::Engine`) e pelo MCP.

## 4. Cenas

Uma cena (`cenas/*.scene.ron`) é o que foi montado no compositor: entidades (assets, geradores,
formas SDF, corpos, modelos, sprites, emissores, prefabs, câmeras, fontes de clima, pinturas de material, marcadores, luzes),
configuração da simulação (`sim`), ambiente (hora, estação, clima, vento), variáveis e a seção
de jogo. É texto legível; a referência completa está em [FORMATOS.md §4](FORMATOS.md#4-cena-sceneron).

Dicas:

- `dim: D2` faz uma cena 2D (vista lateral no plano `z = 0`); os mesmos geradores, regras e
  telas valem nos dois modos. Exemplo: `exemplos/fase-2d`.
- `seed` decide todos os sorteios: a mesma cena com o mesmo seed dá o mesmo resultado, bit a bit.
- A etiqueta `no_chao` assenta a entidade sobre o que estiver embaixo ao montar o mundo e de novo
  ao mover, desfazer, refazer e reproduzir um replay (útil para árvores, casas e corpos sobre
  terreno gerado). Para saber a altura do chão num ponto, o
  exemplo `cargo run -p exemplos-verif --release --example sondar_terreno -- <projeto>` imprime
  uma grade de alturas.
- `referencias` monta outras cenas dentro desta como regiões (os ids ganham o prefixo `id/`).
- Prefabs (`prefabs/*.prefab.ron`) são conjuntos parametrizados com herança viva: a instância
  guarda só os parâmetros e o que foi mudado nela. Podem trazer regras de jogo próprias (a
  concha de `exemplos/fase-2d/prefabs/concha.prefab.ron` tem a interação de pegar e a recompensa).

## 5. Materiais e transições

Cada material (`*.material.ron`) define física (densidade, rigidez, atrito, coesão seca e
molhada, viscosidade, condutividade, calor específico, pontos de fusão, ebulição e ignição, poder
calorífico, absorção de água, resistência a rasgo, fase padrão, granular) e visual (cores seca,
molhada, queimada e congelada, rugosidade, emissão). A biblioteca padrão está em
`assets/materials/` (água, terra, lama, areia, argila, pedra, granito, madeira, carvalho, pinho,
casca, cerne, folha, grama, brasa, cinza, fumaça, vapor, gelo, neve, lava, ferro, vidro, tecido,
corda, osso, carne, músculo, gordura, pele, sangue...).

**Comportamento pela água (reologia).** Um material que absorve água pode mudar de comportamento
conforme a umidade, por uma curva de até 4 pontos (`physics.rheology`, [FORMATOS §8.1](FORMATOS.md#81-material-materialron))
com coesão, viscosidade, fluidez e elasticidade. A terra da biblioteca vai de torrão seco que
esfarela, a úmida de chuva que gruda e molda, a encharcada plástica e a quase lama que escoa
grossa; a lama vai de pasta que segura forma a lodo ralo; areia seca escorre solta, úmida faz
castelo e saturada vira areia movediça; argila, neve e cinza têm curvas próprias. O mesmo vale
para líquidos: água sem elasticidade, lava viscosa que segura a crosta, e um líquido com
`elasticity` alta fica gelatinoso. Fluidez ≥ 0,5 faz um granular escoar como líquido.

As transições (`assets/rules/transicoes.ron`) dizem o que acontece com cada material por
condição: gelo derrete a 0 °C, água ferve a 100 °C, terra com mais de 40% de umidade vira lama,
madeira seca acima da ignição acende, queima soltando fumaça e calor, vira brasa e depois cinza,
água encostada apaga o fogo, lava abaixo da fusão vira pedra...

No projeto, `materiais/*.material.ron`, `materiais/*.composite.ron` e `regras/*.rules.ron`
substituem os padrão de mesmo nome — com recarga a quente: salvar o arquivo muda o mundo que
está rodando (um arquivo com erro não derruba o que estava carregado; o erro aparece nos logs).
Compostos dão camadas por profundidade (casca e cerne num tronco; pele, gordura e músculo num
corpo). Materiais `mb:*` vindos do Blender/MPFB perdem o prefixo; nome sem tabela vira
`desconhecido` (rosa).

## 6. Geradores e importação

**Geradores** (`Gerador(tipo, params)`): `plano`, `caixa_estatica`, `mapa_alturas`, `bloco`
(retícula de partículas: sólida, líquida, granular, rígida, quebrável), `terreno` (ruído com
camadas de solo; solo granular em partículas só numa região ativa), `arvore` (carvalho,
pinheiro, bétula, por idade), `arvore_cenario` (a mesma só no desenho, para enfeitar: não corta nem
queima; tem também o coqueiro; os arbustos, da samambaia ao bambu, valem nas duas), `mata` (milhares delas numa entidade só, por área, semente e densidade), `rocha`, `agua` (lago, rio, caixa: enche do fundo até a superfície),
`agua_cenario` (só a superfície, para mar e lago onde ninguém entra: não molha nem faz boiar),
`sdf`, `spec` e `arquivo` (`*.gen.ron`, `*.sdf.ron`). Parâmetros em
[FORMATOS.md §4.5](FORMATOS.md#45-geradores).

**Construções** (gerador `construcao`, `generators::construcao`): uma casa não é uma placa de
partículas, é feita de **peças reais** — tijolos em fiadas desencontradas, blocos de pedra,
tábuas, vigas, caibros, ripas, telhas, toras —, cada uma um grupo rígido com o formato e o
material dela, unidas por um **ligante** onde se encostam: argamassa, cimento, cola ou barro pela
área de contato; prego, parafuso ou cavilha nos pontos de fixação; corda nas amarrações
([FORMATOS.md §8.4](FORMATOS.md#84-ligantes)). As montagens prontas são `casa`, `ponte`,
`parede_alvenaria`, `parede_madeira`, `piso`, `telhado` (tesouras, caibros, ripas e telhas),
`chamine`, `fundacao`, `barraca`, `tenda`, `cerca` e `lenha`. A construção fica de pé desde o
primeiro passo (as peças nascem encostadas e as unidas por ligante formam um corpo rígido
composto, que se parte nas ligações); cede quando as ligações rompem — impacto, fogo na madeira
pregada, chuva no barro, esmagamento. Os prefabs do modelo de projeto (`casa` de madeira, pedra,
tijolo ou toras; `ponte` de madeira, arco de pedra ou lajes, inteira ou quebrada; `mercado`;
`acampamento`) usam essas montagens; nas cenas, cite-os pelo nome
(`Prefab(caminho: "casa", params: {"material": "pedra"})`). Exemplo:
`cargo run -p world --release --example construcao_cenas`.

**Importação** (crate `import`, com cache em `.evengia/cache/particles/` invalidado pelo hash da
origem):

Modelos com malha e textura estão na [§24](#24-importar-modelos-e-editar-no-blender). Abaixo, o que vira
partículas ou corpo simulado:

- **glTF/GLB como partículas** (`Asset(caminho: "assets/cena.glb")`): malhas voxelizadas em
  partículas com os materiais `mb:*`; nós com nomes de marcador (spawn, gatilho...) viram
  entidades `Marcador` filhas; armaduras viram corpos.
- **MPFB/MakeHuman `.mhm`**: o personagem vira parâmetros do gerador de corpos (altura, massa,
  proporções, idade, músculo, gordura) e um corpo humano com carne.
- **OpenSim `.osim`**: esqueleto, articulações e músculos de Hill (Thelen) do modelo.
- **Os dois juntos**: `Corpo(def: {"osim": "...", "mhm": "..."})` usa o esqueleto e os músculos
  do OpenSim na altura, massa e carne do personagem do MPFB (`exemplos/humano`).

Blender, MPFB e OpenSim são opcionais: o projeto guarda os arquivos exportados e abre sem eles.
O manifesto registra quais foram usados (`dependencias_externas`).

## 7. Corpos e animação

**Personagem de jogo** é um `Modelo` (ou `Sprite`) com `personagem` e `animacao`
([FORMATOS.md §4.9](FORMATOS.md#49-modelos-sprites-e-emissores)): uma cápsula que anda, corre, pula, sobe
degraus, agacha e nada, com clipes escolhidos sozinhos pelo movimento. Os cinco modelos de jogo e os
exemplos usam esse caminho. O resto desta seção trata do **corpo simulado**.

Um corpo articulado (`Corpo(def, controlador)`) é completo por padrão: ossos de partículas,
articulações com ligamentos (cápsula articular), músculos de Hill (excitação → ativação → força),
carne em camadas presa aos ossos e a **pele** — a malha visual que segue os ossos. Vem do gerador
de corpos (`{"species": "Humanoid" | "Quadruped" | "Critter" | "Worm", "height": ..., "mass": ...}`),
de um `*.body.ron`, de `.mhm`/`.osim` ou de um asset.

- **Humano**: a pele é a malha base do MakeHuman (CC0, `assets/modelos/humano_base.evhm`; ver
  `assets/modelos/LICENCA-MakeHuman.md`), ajustada ao esqueleto e aos macros do personagem
  (gênero, idade, peso, músculo); a carne preenche o volume dessa pele.
- **Quadrúpede, criatura, verme, modelos do OpenSim**: pele procedural (união suave das cápsulas
  dos ossos, marching cubes, suavização) com pesos pela distância aos ossos.
- Chaves da carne no `def`: `carne_capsulas: true` (carne leve, em cápsulas em volta dos ossos),
  `ligamentos: false` (sem cápsula articular), `espacamento_carne`; `carne: false` deixa só os
  ossos e é para treino barato, não para cena de jogo ([FORMATOS.md §4.6](FORMATOS.md#46-corpos)).
- A fala (`dialog.line`) mexe a boca do falante (visemas sincronizados com o início da fala).

O render desenha por **malhas** (`render::VisualMode::Malhas`, o padrão): corpos com a pele
deformada pelos ossos, peças de construção, árvores, rochas e formas SDF com a forma delas,
superfícies de líquido e solo reconstruídas (terra, areia, neve e outros granulares soltos viram
uma superfície contínua do monte, refeita só onde o material se mexe). O modo `Particulas` mostra
todas as partículas como esferas, para depuração.

Controladores: `equilibrio` (fica em pé), `marcha_animada` (locomoção assistida por animação,
veja abaixo), `marcha[:padrão[:velocidade]]` (anda sozinho pelos músculos: `passo`, `trote`,
`esquipado`, `salto`, `ondulacao`, `auto`), `animacao:<clipe>`, `jogador` (as ações nomeadas
`andar`, `correr`, `virar`, `parar`, `pular` viram marcha), `externo` e `ia:<arquivo.onnx>`
(política treinada; ver §16), `nenhum` (boneco de pano).

**Locomoção.** A marcha *treinada por músculos* (`marcha`, `marcha_musculos` e as políticas de
IA) está em **alpha**: o humano importado cai e a marcha bípede por músculos quase não sai do
lugar ([IA-LOCOMOCAO.md](IA-LOCOMOCAO.md)). Por isso corpos simulados que precisam andar usam a
`marcha_animada` (`bodies::AnimatedLocomotion`): uma cápsula conduz a
raiz (acompanha o chão, sobe degraus, para nos obstáculos e aceita empurrões), um ciclo de marcha
procedural com IK de pé (o pé de apoio fica plantado) vira a pose, e a física segue essa pose —
músculos, carne e ligamentos continuam simulados. Um impacto forte derruba o corpo (boneco
físico) e ele levanta sozinho (evento `body.got_up`). Humanoides alternam as pernas (com fase de
voo na corrida); quadrúpedes andam em sequência lateral e trotam na corrida. A `marcha_animada` é
o padrão do `jogador` (e de entidades com etiqueta de jogador sem `controlador`) em corpos com
pernas e de corpos com pernas que recebem `andar_ate` da navegação, a menos que o controle seja
`externo`, `nenhum` ou `marcha_musculos` (a marcha dos músculos explícita). Na marcha animada o
eixo `andar` vai até y = 2 (correr) e y negativo anda de costas; `pular` é o pulo da cápsula.

A navegação (`andar_ate` com `destino` ou `alvo`) calcula o caminho pelo terreno e faz o corpo
andar por ele (pela `marcha_animada`, em corpos com pernas); num personagem híbrido, vira a ação
`mover`.

Animação é alvo para os músculos, não pose imposta: o clipe vira alvo das articulações com um
peso de 0 (só física) a 1 (segue o clipe). Clipes embutidos: `acenar`, `apontar`, `agachar`,
`comemorar`; clipes do projeto em `animacoes/<nome>.anim.ron` ou vindos do glTF. Expressões
faciais: `neutro`, `feliz`, `triste`, `raiva`, `surpresa`, `medo`, `dor`, com visemas sincronizados
às falas. Pelas regras: efeitos `Animar` e `Expressao`, faixas `anim:<entidade>` dos roteiros,
`animacao`/`expressao` nos nós de diálogo.

Sensores (contato dos pés, orientação, velocidade, dor, temperatura da pele) alimentam o
equilíbrio, a IA e os eventos `body.step` (pé no chão, com o material) e `body.fell`.

## 8. Clima, água, fogo e eras

O clima é uma grade grossa (`ambiente.grade_clima`) com temperatura do ar, umidade, pressão,
vento e água de nuvem, ligada ao relógio do mundo (hora do dia e estação pela latitude). As
**fontes e condições** colocadas no compositor (`Fonte(...)`) alimentam essa grade:

| Fonte | Para quê |
| --- | --- |
| `Nuvem` | reservatório de água que chove (mm/h) sobre uma área, parada ou levada pelo vento |
| `Nascente` | brota líquido (L/s) num ponto: rios que correm morro abaixo |
| `Vento` | vento regional ou global com rajadas (empurra partículas leves, fumaça, chuva e nuvens) |
| `Ignicao` | esquenta as partículas perto de um ponto num instante: o fogo começa ali |
| `Temperatura` | curva da temperatura do ar por hora e estação, global ou regional |

A chuva vira partículas de água que molham o que tocam (a terra absorve e vira lama; a madeira
encharcada não acende); a água parada evapora devagar; o fogo consome combustível, aquece as
vizinhas por contato e radiação e solta fumaça quente. Tudo isso pelas regras de transição dos
materiais, sem regra de jogo. Veja `exemplos/vale-v1` (o critério da v1.0) e
`exemplos/criatura` (chuva → lama).

**Fogo em vegetação.** O capim e as folhas queimando mandam calor longe (campos
`radiant_fraction`, `plume_fraction` e `flame_reach` do `Burn`, [FORMATOS.md
§8.3](FORMATOS.md#83-regras-de-transição-rulesron)): a chama irradia e a coluna de gases quentes
sobe e deita com o vento. Por isso a frente anda mais a favor do vento e morro acima e pouco
contra o vento, e a copa de uma árvore em cima de capim queimando seca e acende. Folha e casca de
árvore viva repõem pela seiva a água que o ar leva (ação `Replenish`): a copa só acende depois que
o calor do fogo embaixo a seca. O calor de chama que chega à madeira tem teto (o fluxo de quem está
dentro de uma chama, `Ignite.flame_flux_max`), então o tronco verde demora e queima devagar,
enquanto capim e folha, sem teto, pegam rápido. Capim molhado pela chuva freia a frente e o fogo
apaga quando chega à parte encharcada. Para medir: `cargo run -p materials --release --example
fogo_vegetacao` (velocidade da frente, encosta, capim molhado, árvore sobre capim).

**Eras**: acelerar o mundo por anos (`evengia eras --anos N [--snapshot nome]`,
`Engine::fast_forward`, ferramenta MCP, painel de linha do tempo do editor). O mundo inteiro passa
para o nível agregado (biomassa, água, solo, população por região), avança em blocos de dias com
o clima e, de tempos em tempos, uma região é simulada de verdade para recalibrar o modelo. Cada
era gravada vai para `.evengia/eras/` (snapshot completo + `timeline.ron`) e pode ser reaberta
(`Engine::open_era`). Veja `exemplos/eras`.

## 9. Regras de jogo e condições

A seção `game` da cena declara a fase sem código ([FORMATOS.md §5](FORMATOS.md#5-seção-de-jogo-game)):
gatilhos (entrar, sair, permanecer, condição), spawns com ondas, checkpoints, renascimento,
objetivos com dependências e opcionais, vitória e derrota com interação de saída (câmera,
roteiro, tela, música, próxima fase), roteiros (linhas do tempo com faixas de câmera, falas,
animação, expressão, eventos, variáveis e esperas), máquinas de estados, interações, diálogos
com opções e condições, itens e inventários, música por regra, regras simples e movimento
cinemático para entidades sem corpo. Também são dados, sem código:

- **combate**: armas de golpe, de raio e de projétil, munição, resistências, explosões, saque, e inimigos que
  patrulham, veem, ouvem, perseguem, buscam cobertura, avisam o grupo e têm fases de chefe
  ([§5.4](FORMATOS.md#54-combate-e-inimigos));
- **sobrevivência**: fome, sede e afins, receitas, lojas, construção, uso de itens e ciclo de dia
  ([§5.5](FORMATOS.md#55-sobrevivência));
- **corrida**: pontos de volta, voltas e adversários ([§5.6](FORMATOS.md#56-corridas));
- **sensores de partículas**: abrir a porta quando houver 750 kg de água no tanque
  ([§5.7](FORMATOS.md#57-sensores-de-partículas)).

As condições são texto ([FORMATOS.md §6](FORMATOS.md#6-linguagem-de-condições)) e leem tanto o
jogo quanto a simulação:

```text
has('jogador', 'chave') and objective('ponte') == 'done'
water_depth('poco') > 0.5               // água de verdade, em partículas
temperature_in('fosso') > 400           // lava esfriando
burning_in('calor_fogueira') > 0        // fogo
inside('bento', 'beira_remanso') or state('cheia') == 'subindo'
sensor('tanque_cheio') and not daytime()
deaths() >= 3 or time() > 600
```

Os efeitos são os mesmos em todo lugar (`DefinirVar`, `DarItem`, `Falar`, `Camera`, `Mover`,
`Matar`, `Vencer`, `Se`, `Cena(op)`...). Referências de contexto: `@ator`, `@alvo`, `@jogador`.
O runtime emite eventos (`trigger.enter`, `objective.done`, `dialog.line`, `game.won`...) que
chegam aos scripts, às regras (`Regra(evento: ...)`), às máquinas de estados e à UI.

A análise estática (`game::analyze_*`, `evengia validar`, MCP) acha objetivos bloqueados,
ciclos, vitória ou derrota impossíveis e referências quebradas antes de jogar.

Exemplos completos: `exemplos/fase-2d/cenas/enseada.scene.ron` (2D) e
`exemplos/fase-3d/cenas/vale.scene.ron` (3D), ambos comentados.

## 10. Câmeras

As câmeras são entidades da cena (`Camera((...))`); o render só as avalia. Modos: `Head`
(olhos de um corpo ou personagem: primeira pessoa), `ThirdPerson` (braço de mola com colisão; gira pelo
olhar do jogador),
`FixedLookAt` (parada, olhando um alvo), `Fixed`, `Orbit`, `Rail` (trilho para cinemáticas),
`Free`, `Side2D` e `Top2D`. A câmera ativa troca por roteiro (faixa `camera`), por efeito
`Camera(id, transicao: Smooth(duration_s))`, pela saída de vitória/derrota e pela API
(`Engine::set_active_camera`). Em `exemplos/fase-3d` as três câmeras pedidas no critério de pronto
convivem na mesma cena: terceira pessoa (padrão), cabeça do Bento (gatilho do córrego) e fixa
olhando o Bento (gatilho da beira do remanso).

## 11. Interface (UI)

As telas do jogo são `ui/*.ui.ron` ([FORMATOS.md §10](FORMATOS.md#10-telas-de-ui-uiron)): menu
principal, HUD, pausa, opções, inventário, diálogo, vitória, derrota e o que mais o projeto
quiser, com um tema (cores, fontes, estilos) e widgets ligados às variáveis de jogo
(`"Vida: ${var.vida:.0}"`, `visivel: "var.conchas > 0"`), aos objetivos, ao inventário, ao
diálogo ativo, aos volumes e aos controles. Navegação só por teclado ou só por controle (foco
espacial), ponteiro opcional, escala pela menor razão da tela com área segura, recarga a quente.

Há também lista sobre dados do jogo (loja, receitas, placar, saves), minimapa, mira e ícone de item. O
runtime usa ids padrão (`menu_principal`, `hud`, `pausa`, `opcoes`, `inventario`, `fabricacao`, `loja`,
`placar`, `saves`, `vitoria`, `derrota`) e trata os eventos `ir_menu_principal`, `proxima_fase`, `recarregar_checkpoint`,
`carregar_save`, `salvar_jogo` e `restaurar_controles`; telas que o projeto não define vêm de um
conjunto padrão. Os exemplos `ui_*` do crate `ui` renderizam telas fora da tela em PNG.

**Tela de carregamento.** Cobre a abertura do jogo e toda troca de fase, até a imagem estar completa. Enquanto cobre, a
simulação fica parada: vida, relógio e roteiro só começam quando ela abre. Mostra o nome da fase (`nome` da cena), a barra
e, se o tema tiver, uma imagem e dicas: em `textos`, `"carregamento_imagem": "fundo.png"` (arquivo dentro de `ui/`) e
`"carregamento_dicas": "Corra com Shift.|A lama segura o passo."` (separadas por `|`). Uma troca de menos de um terço de
segundo só escurece e clareia. A volta a um checkpoint só ganha a tela quando demora ou quando falta montar a imagem do lugar. O que o jogador aperta durante a carga não vale depois. Se a imagem não terminar em 20 s, a
fase abre assim mesmo, com um aviso no log. Com roteiro automático ou `--passo-fixo` não há tela.

## 12. Áudio: sons, música e falas

O áudio só lê o mundo:

- **Sons físicos** sintetizados na hora a partir dos eventos da simulação: impactos por síntese
  modal (pela categoria do material e o impulso), quebras, fogo, água, vento e passos.
- **Sons de regra** (`game.sons`, efeito `TocarSom`): arquivos WAV ou OGG, ou uma receita sintetizada
  (`tiro`, `espada`, `coleta`, `motor`...), com posição, laço e o alcance em que os inimigos escutam.
- **Música dinâmica** por regras (`audio/*.rules.ron`): estados `exploracao`, `perigo`,
  `combate`, `vitoria`, `derrota`, cada um com faixa, camadas, volume e crossfade (opcionalmente
  entrando no compasso). O jogo decide o estado (`game.musica`, efeito `Musica`, saída de
  vitória/derrota) e emite `music.state`.
- **Falas**: `audio` nas falas de diálogo, roteiro e efeito `Falar`; tocam no canal de vozes com
  duck automático da música e visemas no rosto do falante.
- **Mixer** com canais (música, efeitos, vozes, interface) e master, espacialização, limite de
  vozes e limitador; saídas para o dispositivo, offline (determinística) e nula.

Nenhum som de terceiros: as amostras da engine (`assets/audio/`) são sintetizadas por
`cargo run -p audio --example gerar_amostras`, e as falas dos exemplos por síntese de formantes
(`cargo run -p exemplos-verif --example gerar_falas`, com transcrição fonética em português).

## 13. Controles

Ações nomeadas (`andar`, `olhar`, `pular`, `interagir`, `correr`, `pausa`, `inventario`...) ligadas
a teclas, mouse e controle em `controles.ron`, com contextos (`jogo`, `menu`), ações extras por
fase (`game.acoes_extras`) e remapeamento pelo jogador no menu de opções (as quatro direções do
WASD são partes remapeáveis do eixo `andar`: `andar_frente`, `andar_tras`, `andar_esquerda`,
`andar_direita`), com aviso de conflito,
salvo em `%APPDATA%/Evengia/<projeto>/controles.ron`. O jogador, a IA, os scripts, o teste
automático e o MCP mandam as **mesmas** ações — é assim que os testes dos exemplos jogam as
fases. Referência em [FORMATOS.md §11](FORMATOS.md#11-controles-controlesron).

## 14. Scripts C# com recarga a quente

Quando a regra declarativa não dá conta (comportamento contínuo, ler dados de eventos, chamar
ações com parâmetros), o projeto usa scripts C# em `scripts/`. O host (`evengia-scripthost`,
.NET 10 + Roslyn), carregado dentro do processo do jogo, compila todos os `.cs`, cria uma instância de cada classe que implementa
`IGameScript` (ou herda de `GameScript`) e chama `OnStart`, `OnTick(ctx, dt)`, `OnEvent(ctx, e)` e
`OnStop`. Ao salvar um arquivo, recompila e troca o código com o jogo rodando;
se não compilar, a versão anterior continua e o erro aparece com arquivo e linha. O editor e o
runtime ligam os scripts sozinhos.

Os scripts rodam no fim de cada passo da simulação: um `OnTick` por passo, sem atraso, e o que eles mudam já
aparece no quadro daquele passo. O passo espera por eles: um script que passa de 2 ms com frequência sai no log com
o nome. Laço infinito é interrompido (50 ms por chamada, ou `tempo_maximo_ms` no projeto), e três estouros seguidos
desligam o script até você salvar de novo. Todos os scripts juntos têm um orçamento de 2 a 4 ms por passo
(`orcamento_ms`): passou dele, os ticks que faltam ficam para o passo seguinte, com o `dt` somado. O que controla o
jogador (volante, mira) deve declarar `[Script("volante", Priority = ScriptPriority.Critical)]`, e aí roda sempre. O que
não precisa de todo passo (radar, contagem, música) deve declarar `[Script("radar", Every = 4)]`: roda de 4 em 4 passos,
igual em qualquer máquina, e o `dt` traz o tempo dos quatro. Por isso, conte tempo somando `dt`, não ticks. O `dt` de um tick
interrompido não volta no seguinte: vem em `ctx.LostTime` (`ctx.lostTime` em Lua e TypeScript). O que não dá
para interromper: `Thread.Sleep` e esperas sem fim. O jogo
também pode usar Lua ou TypeScript no lugar de C#: [§14.1](#141-lua-e-typescript).

```csharp
[Script("nina_segue")]
public sealed class NinaSegue : GameScript
{
    public override void OnTick(ScriptContext ctx, float dt)
    {
        var nina = ctx.Entities.Find("nina");
        var lia = ctx.Entities.Find("jogador");
        // ... um passo na direção da Lia a cada tick
        ctx.Entities.MoveTo("nina", novo);
    }

    public override void OnEvent(ScriptContext ctx, GameEvent e)
    {
        if (e.Is("input.action") && e.Get("acao", string.Empty) == "chamar") { /* ... */ }
    }
}
```

O `ScriptContext` dá acesso a simulação, entidades (ações nomeadas, animações, músculos), câmeras,
cena (operações com desfazer, autor `script`), jogo (variáveis, objetivos, condições, eventos,
falas), snapshots e mídia, chamando a engine direto. Para jogos:

| No `ctx` | O que faz |
| --- | --- |
| `Input` | teclas, mouse, controle e ações: `KeyPressed("h")`, `ActionHeld("correr")`, `Axis("lx")` |
| `Audio`, `Ui`, `Effects` | `Play`/`PlayOn`/`PlayAt`/`SetMusic`; `Show`/`Hide`/`IsOpen`; qualquer efeito das regras por `Run(...)`, `Explode`, `EmitParticles`, `SetEmitter` |
| `Physics`, `Animation` | `Raycast`, `SphereCast`, `OverlapSphere`, `OverlapBox`, `Velocity`, `SetVelocity`, `ApplyImpulse`, `IsGrounded`, `Teleport`; `Play` |
| `Weapons`, `Ai` | `Attack`, `Reload`, `Equip`, `Hurt`, `State`; `WalkTo`, `Follow`, `LookAt`, `AlertGroup` |
| `Items`, `Needs`, `Race`, `Save` | inventário, receitas, loja, construção; necessidades; corrida; saves nomeados |

Comandos que as regras podem recusar (atacar, comprar, fabricar) devolvem `CommandResult` com o motivo.
Uma entrada que começa e termina entre dois ticks não é vista: consulte a cada `OnTick`. Exemplos:
`scripting/examples/*.cs`, `templates/jogos/*/scripts/`,
`exemplos/fase-2d/scripts/NinaSegue.cs`, `exemplos/fase-3d/scripts/IaraAcompanha.cs`. Conferir sem
rodar: `evengia-scripthost --check --scripts <pasta>` (ou `evengia validar --scripts`).

Um script C# mínimo (`scripts/Contador.cs`):

```csharp
[Script("contador")]
public sealed class Contador : GameScript
{
    public override void OnTick(ScriptContext ctx, float dt) =>
        ctx.Vars.Set("ticks", ctx.Vars.Get("ticks", 0) + 1);
}
```

### 14.1 Lua e TypeScript

Um projeto usa **uma** linguagem: a dos arquivos de `scripts/` ou a declarada em `projeto.evengia.ron`
(`configuracoes: {"scripts": {"linguagem": "lua"}}`; valores `csharp`, `lua`, `typescript` ou `javascript`, que é o mesmo motor: `.ts` e `.js` podem andar juntos). Duas juntas dão erro.
Lua e TypeScript têm o básico; o C# é o mais completo.

Cada arquivo de `scripts/` devolve (Lua) ou exporta por padrão (TypeScript) uma tabela com `onStart(ctx)`,
`onTick(ctx, dt)`, `onEvent(ctx, e)` e `onStop(ctx)`, as que precisar, e opcionalmente `name` e `order`. Arquivo sem
isso é módulo dos outros: `require("pasta.modulo")` ou `import { x } from "./modulo"`.

- `ctx.vars.get(nome, padrao)`, `ctx.vars.set(nome, valor)`, `ctx.log.info(texto)`, `ctx.step`, `ctx.time`, `ctx.lostTime`.
- `evengia.<Serviço>.<Função>(pedido)`: todas as funções da API, com os nomes e campos de `proto/evengia/v1`.
- `e.type`, `e.source`, `e.target`, `e.data`.

Mínimo em Lua 5.4 (`scripts/contador.lua`):

```lua
local contador = {}

function contador.onTick(ctx, dt)
  ctx.vars.set("ticks", ctx.vars.get("ticks", 0) + 1)
end

function contador.onEvent(ctx, e)
  if e.type == "trigger.enter" then
    evengia.Physics.Teleport { id = e.source, transform = { translation = { x = 0, y = 2, z = 0 } } }
  end
end

return contador
```

Mínimo em TypeScript (`scripts/contador.ts`):

```ts
/// <reference path="../.evengia/tipos/evengia.d.ts" />
export default {
  onTick(ctx, dt) {
    ctx.vars.set("ticks", ctx.vars.get("ticks", 0) + 1);
  },
} satisfies Script;
```

Não há acesso a disco, rede, Node nem npm. Os tipos não são conferidos ao carregar, só tirados: quem confere é o editor
de texto, com `.evengia/tipos/evengia.d.ts` ou `.evengia/tipos/evengia.lua`, gravados ao abrir o projeto. Salvar
recarrega; com erro, a versão anterior continua e o erro traz arquivo e linha.

## 15. Salvamento, checkpoints, replays e voltar no tempo

- **Snapshot** (`*.evsnap`): o mundo inteiro (simulação, materiais, corpos, níveis de detalhe,
  jogo). É o save do jogador (runtime: F5 salva, F9 carrega o mais recente, botões de salvar e
  carregar na pausa; arquivos em `.evengia/saves/`), o snapshot nomeado da API
  (`Engine::save_snapshot`/`load_snapshot`, `.evengia/snapshots/`) e a era.
- **Checkpoint**: volume da seção de jogo que grava um snapshot nomeado dentro do mundo; ao
  morrer, o jogador volta a ele (o mundo inteiro volta, inclusive itens pegos depois). Sem
  checkpoint, renasce no spawn do jogador.
- **Replay** (`*.evreplay`): seed, cena e entradas por passo, com hashes de verificação;
  reproduz a partida bit a bit e aponta o primeiro passo divergente.
- Snapshot de outra versão da simulação não abre: a engine avisa e preserva o arquivo. Replays guardam se
  a simulação rodou na CPU ou na GPU e reproduzem no mesmo motor.
- **Voltar no tempo** no editor: anel de snapshots na memória; as edições de cena feitas no passo
  alcançado ou depois são reaplicadas (voltar no tempo não desfaz o trabalho de autoria).
- **Salvamento automático** (`EngineConfig::salvamento_automatico`): copia o estado no fim de um
  passo a cada intervalo e grava em `snapshots/<nome>_<k>.evsnap` (rodízio) numa thread própria.

**Ritmos** (docs/CONTRACTS.md, seção "Ritmos"): o passo da simulação escolhe entre 100, 75, 50,
33, 25, 16 e 10 ms (livre abaixo de 10 ms, até 2 ms) — no modo adaptativo (padrão do editor e do
runtime) o governador mede o custo de cada passo e usa o menor passo que cabe no tempo; no fixo,
o da cena (padrão sem janela e no treino). Cada troca é uma entrada gravada no replay. As
entradas do jogador entram no começo do próximo passo e a tela desenha interpolando entre os
dois últimos estados. Runtime: `--ritmo adaptativo|fixo:<ms>|cena`; editor: aba Linha do tempo.

## 16. IA e treino

Detalhes em [IA.md](IA.md). Em resumo:

- Agentes recebem observações dos sensores do corpo (e percepção: visão por raios e audição) e
  agem por excitação muscular ou por modulação de um padrão de marcha (CPG).
- Treino por neuroevolução nativa (mundos em paralelo, um por núcleo) ou pelo ambiente Gym
  `evengia_gym` (Python). As políticas são redes pequenas exportadas em ONNX com a configuração
  do agente nos metadados.
- Na cena, `Corpo(..., controlador: Some("ia:politicas/criatura.onnx"))` põe o corpo sob a
  política; a extensão de políticas do crate `agents` (`agents::politicas::PolicyExtension`)
  roda as redes em lote (CPU ou GPU). O editor, o runtime e o `evengia` (`rodar`, `servidor`,
  `evengia-mcp` sem editor) a instalam; o log mostra quais corpos ficaram sob cada política.
- Exemplos: `cargo run -p agents --release --example fase2_criatura` (a criatura na lama) e
  `humano_anda` (o humano do MPFB com músculos do OpenSim). Os projetos `exemplos/criatura` e
  `exemplos/humano` usam as políticas geradas.
- **Alpha**: a locomoção treinada (criatura e humano) e a marcha dos corpos humanos estão em
  estágio alpha — o treino foi adiado; situação e como retomar em
  [IA-LOCOMOCAO.md](IA-LOCOMOCAO.md).

## 17. Teste automático de fases e construção por IA

Detalhes em [IA.md §14](IA.md#14-teste-automático-de-fases-e-construção-assistida-por-ia).

- **Teste automático de fases** (`agents::playtest`): agentes jogam a fase em headless, muitas
  vezes em paralelo, pelas ações nomeadas (`andar`, `pular`, `interagir`), e relatam se ela é
  vencível, onde travam, quanto tempo levam e onde morrem, com mapas de calor e o replay das
  partidas problemáticas. No editor, aba "Teste de fase" (as partidas problemáticas abrem como
  replay passo a passo). Para um teste roteirizado com a API, veja
  `crates/exemplos-verif/examples/verificar/fase_2d.rs`; para um teste em dados, as partidas
  `testes/*.partida.ron` ([FORMATOS.md §18](FORMATOS.md#18-testes-jogados)).
- **Construção por IA** (`agents::builder`): no editor, aba "Construção por IA". O pedido
  ("vila ribeirinha com ponte quebrada e uma missão de resgate") vira um rascunho: uma lista de
  mudanças (operações de cena e de regras de jogo) que você aceita ou descarta uma a uma; as
  aceitas entram no desfazer com autor `ai-builder`, uma por passo. Usa o motor-llm local quando
  ele está aberto, senão o planejador local por regras; a validação confere a análise da fase,
  vitória e derrota alcançáveis e roda um teste curto.

Pela linha de comando, `evengia playtest [projeto] [--todas] [--min-vitorias 20]` joga as cenas sem
janela e termina com erro se o critério não for cumprido; `--gravadas` joga as partidas de `testes/`
([COMO-RODAR.md §5.3](COMO-RODAR.md#53-cli-evengia)). Pelo Claude Code: `ia_playtest`, `ia_rascunho_fase` e
`ia_rascunho_aplicar` ([MCP.md §6.11](MCP.md#611-ia-e-projeto)).

## 18. Mundo aberto

- **Gerar**: `evengia mundo [--saida cenas/mundo.scene.ron] [--seed S] [--tamanho M] [--params P]`
  gera relevo por regiões, rios e lagos, estradas, vilas e cidades (prefabs do projeto),
  vegetação e rochas, e grava como cena autoral editável. Cada entidade gerada tem as etiquetas
  `gerado`, `regiao:r_x_z` e `hash:`; regenerar uma região (outro seed de detalhe) preserva o que
  foi editado ou criado à mão.
- **Rodar**: os níveis de detalhe (crate `sim-lod`, extensão `lod`) mantêm ativo (partículas no
  `Sim` principal) só o que está perto dos focos (câmera, entidades `jogador`), reduzido (sim
  próprio por região, mais grosso) o que está a média distância, agregado (números por região)
  o que está longe, e em disco (`.evengia/regioes/`) o que está muito longe — e trazem de volta
  quando o foco se aproxima. Corpos com `especie` viram população no agregado e voltam como corpos
  novos. Construções, árvores e rochas numa região reduzida ficam **congeladas** fora do `Sim` da
  região (não custam passo e voltam idênticas). A que ainda se mexe quando o foco se afasta segura a
  região no nível ativo até parar, por no máximo 360 passos; a que nunca para congela na pose em que está. A que
  está em chamas segura a região até o fogo acabar, por no máximo três minutos (10 800 passos); depois disso, ou com
  mais de oito regiões à espera, ela continua queimando no `Sim` da região reduzida. Só o nível agregado para o fogo.
- **O mundo nasce no nível certo**: ao abrir, as entidades com partículas que ficam em regiões
  longe dos focos da cena (câmera ativa e jogador) ficam **adormecidas** — estão na lista de
  entidades, com definição e transformação, mas sem partículas nem corpo — e só são construídas
  quando a região delas sobe para reduzido ou ativo (ou antes de uma era). Terreno e colisores
  estáticos sempre são construídos. Abrir um mundo grande custa só o que está perto.
- **Streaming com orçamento**: cada passo faz no máximo algumas subidas de nível (as regiões mais
  perto dos focos primeiro), algumas descidas (as mais longe primeiro) e algumas leituras e
  gravações de região em disco; o que sobra fica para os passos seguintes, então andar pelo mundo
  não trava o passo.
- **Ajuste por projeto**: `configuracoes.lod` no `projeto.evengia.ron` escolhe tamanho da região,
  raios de cada nível, histerese, orçamentos e se as entidades longe nascem adormecidas
  ([FORMATOS.md §3](FORMATOS.md#3-manifesto-do-projeto-projetoevengiaron)). A visualização de
  níveis de detalhe do editor mostra as regiões e o nível de cada uma.
- Exemplo: `exemplos/mundo-aberto` (16 km², gerado por
  `cargo run -p exemplos-verif --release --example gerar_mundo_aberto`), com um viajante e aldeões
  híbridos e uma rotina por hora do dia. Corpos rígidos longe do jogador ficam suspensos
  (`configuracoes.rigidos`); use a etiqueta `sempre_ativo` em quem não pode parar.

## 19. Projeto portátil

Tudo o que o projeto precisa está na pasta: `evengia empacotar [pasta] [--saida x.evpack]` gera um
zip sem `.evengia/`, caches e temporários, e `evengia desempacotar <x.evpack> <pasta>` abre em
outra máquina; a engine reconstrói os caches ao abrir. Caminhos absolutos ou que saem do projeto
são recusados (pela engine e pelo MCP). O manifesto registra a versão da engine, as versões dos
formatos e as ferramentas externas usadas. O `.evpack` é para quem edita; para o jogador, exporte
([§27](#27-exportar-o-jogo)).

Para levar a **engine** junto (rodar noutra máquina sem instalar nada), monte o portátil:
`evengia dist --portatil [--zip]` ou `tools/portatil.ps1`
([COMO-RODAR.md §5.3](COMO-RODAR.md#53-cli-evengia)). Os atalhos, os requisitos e o roteiro de testes estão no
`LEIA-ME-PORTATIL.md` que vai na raiz dele.

## 20. Claude Code, Codex e Grok pelo MCP

Um programa de IA de linha de comando comanda o projeto aberto no editor: as mudanças aparecem na hora e entram
no desfazer com autor `claude`. Ele também abre, joga e mede o jogo de verdade (`jogo_*`), comanda o Blender
(`blender_*`), cria sons (`som_sintetizar`), gera assets (`asset_*`) e exporta.

1. No editor, **Ferramentas externas → Programas de IA (MCP)**: registre no programa que você usa. Ou, num terminal,
   `evengia mcp registrar claude` (`codex`, `grok`). Uma vez basta para todos os projetos.
2. Reinicie o programa, se ele estava aberto, e abra o seu projeto no editor.
3. Peça o que quiser. A ferramenta `guia` ensina a engine ao programa.

As ferramentas são agrupadas (leitura, visão, modelagem, cena, jogo, código e arquivos, execução, validação, IA e projeto),
cada grupo com permissão `permitir`, `confirmar` ou `bloquear`, com modo somente leitura e modo autônomo
([§25](#25-gasto-modo-autônomo-e-licenças)). Abrir outro projeto ou agir fora da pasta sempre pede o seu aceite, no editor.

Sem o editor, o `.mcp.json` do projeto registra o servidor para quem abre a pasta dele no Claude Code. Ver
[MCP.md](MCP.md).

**Registrar à mão.** `<evengia-mcp>` é o caminho completo de `bin\evengia-mcp.exe`; `evengia mcp registrar <programa>
--mostrar` escreve o comando pronto.

| Programa | Comando | Conferir |
| --- | --- | --- |
| Claude Code | `claude mcp add --scope user evengia -- <evengia-mcp> --editor` | `claude mcp get evengia` |
| Codex | `codex mcp add evengia -- <evengia-mcp> --editor --perfil essencial` | `codex mcp get evengia` |
| Grok | `grok mcp add evengia -- <evengia-mcp> --editor` | `grok mcp list` |

No Codex, prefira `evengia mcp registrar codex`: ele também aumenta o prazo das chamadas, de 60 para 900 s, e exportar ou
jogar um roteiro passa de um minuto.

**O primeiro projeto.** Aberto numa pasta sem projeto da Evengia, o programa cria um nela, ou numa subpasta nova, sem
precisar do editor. Só o primeiro: o seguinte pede o seu aceite. Ele não troca nenhum arquivo seu: se algum já existe, não grava nada e diz qual. Também não cria na
raiz do disco, na sua pasta de usuário, na Área de Trabalho, em Documentos, em Downloads nem em pastas do sistema; nas
suas, uma subpasta serve. Para tirar esse caminho, ponha `"projeto_criar": confirmar` ou `bloquear` em `ferramentas`, no
`.evengia/mcp-permissoes.ron` da pasta.

**O que ele vai pedir.** Jogar, exportar, criar outro projeto e apagar arquivo pedem o seu aceite numa janela do editor,
que diz qual programa pede e o que vai acontecer. Marque "Lembrar" para não repetir. Sem o editor aberto, esses pedidos
são recusados, e o programa repassa a você o que fazer. O jogo abre numa janela na sua tela.

**O caminho de um jogo**, para o programa e para quem confere o trabalho dele:

1. `guia`, sem argumentos: o fluxo, as convenções e a lista de assuntos.
2. `modelos_de_jogo` e `projeto_criar`, com `modelo` ou sem; `cena_nova` para uma fase do zero.
3. `modelo_colocar`, `luz_criar`, `camera_definir`, `jogo_elemento`, `ui_escrever`, `som_sintetizar`, `arquivo_escrever` (C#).
   Olhar com `print`.
4. `projeto_validar` com `scripts: true`, `jogo_analisar`, `cena_salvar`.
5. `jogo_abrir`, `jogo_roteiro`, `jogo_print`, `jogo_erros`. Corrigir e repetir: script e tela recarregam com o jogo aberto.
6. Gravar em `testes/` uma partida que vence e outra que perde; `verificar_pronto`.
7. A fase nova na `cena_inicial` de `projeto.evengia.ron`; `jogo_exportar`; `tarefa_estado` até concluir.

## 21. ModBridge

A `api` tem um adaptador nativo do ModBridge (`api::modbridge`) que serve o Control API
(`proto/modbridge/v1/control.proto`) em `127.0.0.1:47910`; o host do ModBridge conecta com
`MODBRIDGE_CONTROL=tcp://127.0.0.1:47910` (protocolo 1.9), e os cérebros, scripts e exemplos dele rodam sobre a
engine, com as capacidades extras `sim.batch_agents`, `sim.snapshot`, `sim.fast_forward` e
`sim.genome`. Para experimentar: `cargo run -p api --example modbridge_ponte` (cena de
demonstração com o jogador, dois NPCs, um muro e uma pedra que cai) ou `pwsh crates/api/tools/modbridge_demo.ps1` (sobe o
exemplo e roda o host do ModBridge contra ele). Ver [IA.md §13](IA.md#13-adaptador-nativo-do-modbridge).

Nos executáveis (`evengia-runtime`, `evengia-editor`, `evengia servidor`) o adaptador sobe com a
opção `--modbridge [endereço]`, com a variável `EVENGIA_MODBRIDGE` definida ou com
`configuracoes: {"modbridge": true}` (ou o endereço, `"tcp://127.0.0.1:47910"`) no
`projeto.evengia.ron`; o endereço sai no log. Assim um projeto pode ligar o ModBridge para quem
abrir o jogo, sem opção na linha de comando.

> **Alpha**: o adaptador não implementa todas as capacidades do Control API (ver
> [IA.md §13](IA.md#13-adaptador-nativo-do-modbridge)).

## 22. Os projetos de exemplo

| Projeto | O que demonstra |
| --- | --- |
| `exemplos/fase-2d` | Fase 2D completa (Fase 6): plataformas, água funda, lava, fogo de verdade, NPC com diálogo e falas com áudio, objetivos com dependências, vitória e derrota, checkpoints, roteiro de abertura, máquina de estados, música por regra, UI completa, ação extra da fase e script C# |
| `exemplos/fase-3d` | Fase 3D completa (Fase 6 e critério de pronto): terreno gerado, árvores, córrego e remanso, chuva, jogador e companheira híbridos, diálogo, roteiro, música, UI, checkpoint e save, três câmeras na mesma cena |
| `exemplos/vale-v1` | Critério v1.0: terreno, árvores, rio, chuva, vento e fogo interagindo sem regra nenhuma |
| `exemplos/criatura` | Fase 2: criatura de quatro patas por política treinada (locomoção em alpha) em terra que vira lama com a chuva |
| `exemplos/mundo-aberto` | Mundo de 16 km² do worldgen com streaming de regiões com orçamento, entidades longe adormecidas até o viajante chegar perto, aldeões híbridos e rotina por hora (`configuracoes.lod` no manifesto) |
| `exemplos/eras` | Critério v1.0: mundo acelerado por 100 anos e reaberto nos anos 0, 50 e 100 |
| `exemplos/humano` | Critério v1.0: humano do MPFB com músculos do OpenSim por controlador treinado (locomoção em alpha; critério pendente) |

Na versão 2, os personagens de `fase-2d`, `fase-3d`, `vale-v1`, `mundo-aberto` e `eras` (o visitante) passaram
a modelos com animação; água, lava, fogo, terreno e construções continuam de partículas. `criatura` e
`humano` são corpos simulados de propósito, assim como os bichos e aldeões de `eras`, que viram população.
Meta: 1080p com 99% dos quadros em até 16,7 ms. Resultado: a medir (fase 11).

Os cinco modelos de jogo estão na [§23](#23-criar-um-jogo).

Verificar todos (valida cada arquivo e roda cada projeto sem janela, num roteiro que confere o
que ele demonstra):

```
cargo run -p exemplos-verif --release --example verificar_projetos
cargo run -p exemplos-verif --release --example verificar_projetos -- fase-2d fase-3d
cargo run -p exemplos-verif --release --example verificar_projetos -- --so-validar
```

Abrir no editor ou jogar: `evengia-editor --projeto exemplos/fase-2d`,
`evengia-runtime --projeto exemplos/fase-3d`.

## 23. Criar um jogo

Três caminhos, que se misturam: o projeto é o mesmo.

### Pelo chat (beta)

Precisa do motor-llm aberto ([IA.md §10](IA.md#10-ia-de-linguagem-e-geração-o-motor-llm)).

1. No editor, crie um projeto e abra a aba **Chat**.
2. Confira os modelos por função e, se quiser usar modelo pago ou online, defina o teto em **Gasto**
   ([§25](#25-gasto-modo-autônomo-e-licenças)). "Usar o padrão" deixa a escolha com o motor-llm.
3. Marque **Criar um jogo completo**, descreva o jogo e envie. Sem a marca, o pedido é uma mudança
   pontual no projeto. Imagens podem ser coladas ou arrastadas.
4. O agente planeja, parte de um modelo de jogo, gera assets, programa, joga, olha os prints e corrige. O
   plano, as ferramentas e o custo aparecem na conversa; dá para pausar, cancelar e **desfazer um pedido
   inteiro**, cena e arquivos juntos.

Quem decide se o jogo está pronto é a engine: compila, valida, vence e perde pelo roteiro, roda sem
erro e mantém 99% dos quadros em até 16,7 ms em 1920×1080, sem sincronia vertical. Se não
conseguir, o agente para e diz por quê. A conversa fica em `.evengia/estudio/` e pode ser retomada.

### Por um modelo de jogo

No editor, **Novo projeto** e escolha o modelo; no Claude Code, `modelos_de_jogo` e `projeto_criar`. O
`evengia novo` cria só o projeto básico.

| Modelo | Jogo | O que mostra |
| --- | --- | --- |
| `acao-primeira-pessoa` | Posto Avançado | armas de fogo, patrulhas que veem e ouvem, ondas, chefe de três fases |
| `acao-terceira-pessoa` | O Medalhão do Vale | espada, arco, loja, missão, plataformas, chefe |
| `aventura-sobrevivencia` | Ilha do Sinal | coleta, fome, sede e frio, fabricação, construção, três noites |
| `corrida` | Volta Rápida | duas pistas, três rivais, atoleiro de lama em partículas |
| `quebra-cabeca-particulas` | A Represa | água, areia, gelo e lava como peças do quebra-cabeça |

Todos têm menu, HUD, som, save, vitória e derrota, teclado e controle, scripts C# comentados e partidas
de teste. Leia o `ROTEIRO.md` do modelo antes de mudar: mapa dos arquivos, receitas e limites.

### À mão

1. `evengia novo meu_jogo` e `evengia-editor --projeto meu_jogo`.
2. Monte o cenário com formas prontas (`Modelo((caminho: "forma:caixa", fisica: Some((tipo: Estatico))))`) e ponha
   as partículas só onde são o assunto.
3. O jogador: `Modelo` com etiqueta `jogador`, `personagem` e `animacao`; câmera `ThirdPerson` ou `Head`.
4. Regras na aba Jogo ou no arquivo da cena ([§9](#9-regras-de-jogo-e-condições)); telas em `ui/`; C# só
   para o que a regra não faz.
5. Toque, corrija, `evengia validar`. Grave uma partida que vence e uma que perde em `testes/`.

## 24. Importar modelos e editar no Blender

Ponha o arquivo em `assets/` (arrastando para o editor, ou pela ferramenta `asset_importar`, que também
registra a procedência) e use `Modelo((caminho: "assets/arquivo.glb"))`.

- **GLB e glTF** são lidos direto. **FBX, OBJ e `.blend`** são convertidos pelo Blender 5.0 ou mais novo, que
  precisa estar instalado; o resultado fica em cache e o jogo exportado não depende dele.
- Texturas, PBR, pele, clipes, formas de expressão, luzes e hierarquia são mantidos; o que não couber
  vira aviso. A engine cria os níveis de detalhe que faltarem.
- **Frente e escala**: exporte no padrão do glTF (no Blender, o modelo olha para -Y), em metros, com a origem
  dos personagens nos pés.
- **Nomes que valem**: `porta_col` é o colisor de `porta` e não é desenhado; `arvore_lod1` é um nível de
  detalhe; ossos `mao.R` e afins servem de encaixe. Clipes com os nomes `parado`, `andar`, `trotar`, `correr`,
  `preparar_pulo`, `pular`, `cair`, `aterrissar`, `atacar`, `ferido`, `morrer`, `agachar` e `nadar` são achados sozinhos.

**Abrir no Blender** (hierarquia ou inspetor, em beta): o modelo abre ligado ao projeto pelo add-on da
engine; salvar lá (Ctrl+S) troca o arquivo do projeto, e o jogo recarrega. Sem o add-on ou com Blender
antigo, abre uma cópia solta, e a exportação de volta é manual. O Blender é achado sozinho ou por
`EVENGIA_BLENDER`; sem a variável, vale o caminho informado em Ferramentas externas, também na importação. Para ligar um
Blender que já está aberto, copie um convite no menu **Ferramentas externas** e clique no painel Evengia dele (o
add-on precisa estar instalado nesse Blender).

A IA usa o mesmo add-on para modelar, limpar malhas geradas, criar armadura e clipes prontos, assar
texturas e fazer prévias (`blender_estado` com `operacoes` lista tudo). O add-on é GPL e roda em processo
separado; nada dele entra no jogo.

## 25. Gasto, modo autônomo e licenças

São decisões suas, por projeto. Ficam em `%APPDATA%/Evengia/ia/`, fora da pasta do projeto: um projeto
baixado não chega com nada liberado, e nenhuma ferramenta da IA as muda.

- **Teto**: em dólares e em tokens, na página Gasto do chat ou com `evengia teto --usd 5` (pede confirmação
  no terminal). Sem teto, nada pago roda; modelos deste computador não custam dólares. Cada geração
  reserva o custo antes. Conversa com modelo sem preço conhecido só roda com teto de tokens; geração sem
  preço conhecido é recusada. O mesmo livro vale para o chat e para o Claude Code.
- **Reservas de uma queda**: um pedido em andamento quando o programa fechou continua contando até ser
  acertado (chat, ou `evengia teto --pendentes` e `--encerrar <id>`).
- **Modo autônomo**: ligado só no editor. A IA cria, muda e apaga arquivos, compila e roda C# e abre o
  jogo sem pedir confirmação, dentro da pasta do projeto. Continuam com você o teto, as licenças, o
  uso de modelos online e o que age fora da pasta. Código C# e Python rodam como o seu usuário, sem
  isolamento: ligue só em projeto de confiança.
- **Modelos online** ficam desligados até você aceitar enviar dados a provedores; as chaves ficam só na
  tela do motor-llm. Baixar um modelo exige ler e aceitar a licença dele.
- **Licenças dos assets**: cada arquivo gerado ou importado é registrado em `assets/procedencia.ron`
  ([FORMATOS.md §17](FORMATOS.md#17-procedência-dos-assets-assetsprocedenciaron)). Restrição (por exemplo,
  "não comercial") e licença desconhecida geram aviso, e **não bloqueiam**: conferir é com você.

## 26. Qualidade gráfica e placa de vídeo

Níveis: `baixa`, `media` (padrão), `alta`, `ultra` e `auto`, que começa em `alta` e ajusta a escala de
resolução (e, no limite, o nível) para manter o tempo por quadro. No jogo: menu de opções, F6 ou
`--qualidade`.

**Chamas** (menu de opções): `Completas`, `Simples` (os fogos próximos também usam a forma parada, mais barata) ou
`Desligadas` (o que queima só brilha). A cor e a fumaça de cada combustível ficam no arquivo do material
([FORMATOS §8](FORMATOS.md#8-materiais-compostos-e-regras-de-transição)). Fogo de enfeite, sem simulação: um `Emissor` com a etiqueta
`chama:madeira:40` (material e kW).

A placa padrão é a mais potente. Para escolher outra, use o menu de opções, `--placa 1660` (parte do
nome) ou a variável `EVENGIA_PLACA`, que também vale para o editor.

A sincronia vertical (menu de opções) segue o monitor. Quando a tela é composta devagar demais (a Área de Trabalho Remota
cai a uns 16 quadros por segundo com o cliente parado ou minimizado), o jogo passa a seguir o relógio, a 60 por segundo,
e volta sozinho quando ela se recupera: o jogo e os controles não ficam lentos junto.

A simulação escolhe entre CPU e GPU ao abrir a cena, medindo as duas; `EVENGIA_SIM_GPU=0` força a CPU. Se
o jogo ficar lento: menos partículas ativas, personagens híbridos no lugar de corpos simulados e
colisor só no que precisa. F3 mostra onde vai o tempo.

Metas em 1080p, com 99% dos quadros em até 16,7 ms: `alta` na RTX 3080 Ti, `media` na GTX 1660 Super.
Resultado: a medir (fase 11).

## 27. Exportar o jogo

**Projeto → Exportar jogo** no editor (o destino precisa ficar fora da pasta do projeto),
`evengia exportar <projeto> --nome "Meu jogo" --versao 1.0.0 --icone icone.png` ou a ferramenta
`jogo_exportar` (beta). O padrão é `<projeto>-exportado/`, ao lado do projeto; dentro dele é recusado.
Uma exportação só troca outra que o exportador criou e em que ninguém pôs arquivos: ele deixa a marca
`.evengia-exportacao.json` na pasta e, sem ela ou com algo a mais, recusa e diz por quê. Só Windows.

Sai uma pasta, e um `.zip`, com o executável de nome, versão e ícone próprios, os dados empacotados, só o
que o jogo usa da biblioteca da engine e `LICENCAS.txt`. O editor, as fontes C# e os seus caminhos não
vão. O jogador não precisa instalar nada; saves e opções dele ficam em `%APPDATA%\Evengia\<id do jogo>`.

Antes de distribuir, leia os avisos do fim da exportação: são as licenças e o que ficou de fora.

O `LICENCAS.txt` já traz o que a licença da Evengia pede de um jogo: "Feito com Evengia", a licença e
o endereço do código da versão usada. Mantenha o arquivo junto do jogo. Vender o jogo é gratuito até US$ 200 mil
de receita bruta por ano; acima disso há taxa, declarada por trimestre (`LICENCA.md`). Os modelos
mostram "Feito com Evengia" no menu principal; essa linha é opcional.
