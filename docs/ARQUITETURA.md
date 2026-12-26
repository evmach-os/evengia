# Evengia — Arquitetura

Visão de como a engine é montada e de como um passo da simulação atravessa os módulos. Tudo aqui
foi conferido no código (nomes de crates, tipos e funções reais). Os contratos entre módulos
(dependências, formatos, portas, convenções) estão em [`CONTRACTS.md`](CONTRACTS.md); este documento
explica como as peças funcionam.

> **Estado.** A versão 2 (mundo híbrido, quadro publicado, GPU por cena, estúdio, exportação) está em
> **beta**: escrita, com testes, ainda não executada nem medida. O adaptador do ModBridge e a locomoção
> por músculos são **alpha**.

## Sumário

1. [Ideia central](#1-ideia-central)
2. [Módulos](#2-módulos)
3. [Diagrama de dependências](#3-diagrama-de-dependências)
4. [Um passo da simulação, de ponta a ponta](#4-um-passo-da-simulação-de-ponta-a-ponta)
5. [Entradas: o único caminho de mudança](#5-entradas-o-único-caminho-de-mudança)
6. [Snapshot, replay, voltar no tempo e linha do tempo](#6-snapshot-replay-voltar-no-tempo-e-linha-do-tempo)
7. [Determinismo](#7-determinismo)
8. [Threads e processos](#8-threads-e-processos)
9. [Níveis de detalhe (LOD) e streaming](#9-níveis-de-detalhe-lod-e-streaming)
10. [Clima](#10-clima)
11. [Eras](#11-eras)
12. [GPU, quadro publicado e render](#12-gpu-quadro-publicado-e-render)
13. [Áudio](#13-áudio)
14. [Scripts C#](#14-scripts-c)
15. [MCP, IA, Blender, exportação e ModBridge](#15-mcp-ia-blender-exportação-e-modbridge)
16. [Formatos versionados e migração](#16-formatos-versionados-e-migração)
17. [Mundo híbrido](#17-mundo-híbrido)

---

## 1. Ideia central

A Evengia é uma engine "invertida": o centro é uma simulação de partículas com material, ligadas
por restrições e resolvidas por XPBD (`sim-core`), e o jogo é uma camada por cima. Camadas, de
baixo para cima:

1. **Simulação** (`sim-core`): partículas, restrições, solver, eventos físicos. Não conhece
   render, editor, jogo nem IA.
2. **Conteúdo e física de alto nível** (`materials`, `visual`, `rigid`, `bodies`, `generators`, `import`,
   `blender`, `sim-lod`, `nav`): materiais, modelos com malha, corpos rígidos, corpos simulados, geradores,
   importadores, níveis de detalhe, navegação.
3. **Mundo** (`world`): cena autoral, `World` com extensões, quadro publicado, clima, relógio, snapshot,
   replay, eras, projeto.
4. **Jogo** (`game`, `ui`): regras declaradas na cena, runtime de jogo, condições, controles, interface.
5. **API** (`api`): o único ponto por onde editor, runtime, scripts C#, IA e MCP mexem no mundo
   (`Engine` em processo, gRPC local, memória compartilhada).
6. **IA e ferramentas** (`motor`, `mcp`, `estudio`, `agents`, `exportar`).
7. **Cascas** (`editor`, `runtime`, `cli`, `agents-py`, `scripting/`).

`render` e `audio` só leem o quadro publicado.

## 2. Módulos

A tabela de crates, com responsabilidade e dependências, está em
[CONTRACTS.md §1](CONTRACTS.md#1-módulos-e-dependências). Bibliotecas externas de peso:

| Crate | Usa |
| --- | --- |
| `sim-core`, `render`, `agents` | `wgpu` |
| `rigid` | Rapier (`rapier3d`, `rapier2d`), com determinismo entre execuções |
| `import` | `gltf`, `meshopt` (níveis de detalhe), `mikktspace` (tangentes), `image`, `notify` |
| `motor`, `api` | `tonic`, `tokio` |
| `mcp` | `axum`, `hyper`, `tokio` |
| `audio` | `cpal`, `lewton` (OGG), `hound` (WAV) |
| `editor`, `runtime` | `eframe`, `egui`, `gilrs`; `bevy_ecs` só no editor |
| `agents-py` | `pyo3` (abi3-py39) |

Projetos .NET (`scripting/`, solução `Evengia.Scripting.sln`, `net10.0`):

| Projeto | Responsabilidade |
| --- | --- |
| `Evengia.Protocol` | Cliente gRPC gerado de `proto/evengia/v1/engine.proto` e `gameplay.proto` (namespace `Evengia.Protocol.V1`) |
| `Evengia.Sdk` | SDK dos scripts: `IGameScript`/`GameScript`, `ScriptContext`, `EngineClient`, APIs do `ctx` ([GUIA §14](GUIA.md#14-scripts-c-com-recarga-a-quente)), `SharedMemoryReader` |
| `Evengia.ScriptHost` | Executável `evengia-scripthost`: compila `scripts/` com Roslyn, carrega em `AssemblyLoadContext` coletável, hot reload, conversa com o núcleo por gRPC |
| `Evengia.FakeEngine` (`tools/`) | Núcleo falso (gRPC em memória) para demos e testes do host |

Contratos gRPC em `proto/`: `evengia/v1/{engine,gameplay}.proto`, `motorllm/v1/motorllm.proto`,
`modbridge/v1/{common,control}.proto` e `onnx/onnx.proto`.

## 3. Diagrama de dependências

Só as arestas principais (as que não se deduzem de outra); a lista exata está no contrato.

```mermaid
graph TD
    materials --> simcore[sim-core]
    visual --> simcore
    rigid --> visual
    blender --> visual
    simlod[sim-lod] --> materials
    nav --> simlod
    bodies --> materials
    generators --> bodies
    import --> generators
    import --> blender
    world --> import
    world --> rigid
    world --> simlod
    game --> world
    ui --> world
    render --> world
    audio --> world
    exportar --> world
    api --> game
    api --> nav
    agents --> api
    agents --> motor
    runtime --> render
    runtime --> audio
    runtime --> ui
    runtime --> agents
    runtime --> exportar
    mcp --> agents
    mcp --> ui
    mcp --> exportar
    mcp -. só runtime::controle .-> runtime
    estudio --> mcp
    editor --> estudio
    editor --> render
    cli --> estudio
    cli --> render
    agentspy[agents-py] --> agents
    scripts --> api
    scripthost[scripting/ C#] -. hostfxr .-> scripts
```

Versão resumida em camadas (texto):

```text
 cascas      editor     runtime     cli (evengia, evengia-mcp)     agents-py     scripts [scripting/ C#]
 IA          estudio → mcp → agents                exportar        motor (→ motor-llm)
 API         api  (Engine, EngineHandle, gRPC, shm, HeadlessPool, extensões api/nav)
 jogo        game       ui       render (lê o quadro)       audio (lê o quadro)
 mundo       world  (World, extensões, quadro publicado, clima, snapshot/replay, projeto)
 conteúdo    import → generators → bodies     blender     rigid     sim-lod     nav
 base        materials     visual
             sim-core
```

## 4. Um passo da simulação, de ponta a ponta

```mermaid
sequenceDiagram
    participant T as Thread evengia-simulacao (EngineHandle)
    participant E as api::Engine
    participant W as world::World
    participant X as Extensões (materiais, assets, corpos, rigidos, lod, jogo, api, nav, extras)
    participant S as sim_core::Sim
    participant H as EventHub / gRPC / shm
    T->>E: due_steps(decorrido) → n
    loop n vezes (lock liberado entre passos)
        T->>E: step_once()
        E->>W: step()
        W->>W: climate.step(sim, clock)
        W->>X: before_step (em ordem)
        W->>X: antes_da_fisica (colisores móveis no Sim)
        W->>S: step() (solver XPBD, CPU ou GPU)
        W->>X: depois_da_fisica (impulsos e passo rígido)
        W->>W: clock.advance(dt)
        W->>X: on_step (em ordem; jogo = GameRuntime)
        W->>W: reconstruções, monta eventos, limpa partículas mortas
        W->>X: on_events(eventos)
        W->>W: pedidos de snapshot/restauração
        E->>E: replay (after_step), anel de voltar no tempo
        E->>H: publish_step (assinantes, tick), write_shm
        E->>E: publica o QuadroMundo
    end
```

### 4.1 Quem chama o passo

- **Tempo real** — `api::EngineHandle` (`crates/api/src/handle.rs`): a thread
  `evengia-simulacao` roda `laco`. Pausado, espera 250 ms ou um sinal de "acordar" (mandado por
  `with_mut`/`call_mut`). Tocando, chama `Engine::due_steps(agora − último)`: acumula
  `decorrido × velocidade` e devolve `floor(acumulador / dt)` passos, limitados a
  `passos_max_por_avanco` (padrão 8) × `ceil(velocidade)`; o excesso é descartado e contado. Cada
  passo é um `Engine::step_once()` com o lock da engine, liberado de forma justa
  (`MutexGuard::unlock_fair`) entre passos para que chamadas gRPC/MCP/editor entrem no meio.
  Depois espera `time_to_next_step()` (no máximo 1 s).
- **Laço de quadros sem `EngineHandle`** — `Engine::advance(decorrido)`: mesmos passos devidos.
- **Quadro a quadro** — `Engine::step(n)` (gRPC `Simulation.Step`): pausa e dá `n` passos (0 = 1).
- **Treino** — `api::HeadlessPool` chama `World::step` direto em N mundos (sem replay, sem
  eventos aos assinantes, sem memória compartilhada; ver [§8](#8-threads-e-processos)).

### 4.2 `api::Engine::step_once` (`crates/api/src/engine/mod.rs`)

1. Mede o tempo de parede do passo (`Instant`), só para métricas (`Tempos`, média móvel
   0,95/0,05); o relógio nunca entra na simulação.
2. `self.world.step()`.
3. Incrementa `revisao` (invalida o cache do `state_hash`).
4. Detecta salto: se o mundo restaurou um snapshot dentro do passo (checkpoint, renascimento),
   `step_index` não é `antes + 1`; reinicia os ticks dos assinantes.
5. Gravação de replay em andamento: se o passo voltou para antes do início, a gravação é
   descartada; senão `ReplayRecorder::after_step` (hash de verificação a cada
   `replay_intervalo` passos, padrão 10).
6. Anel de voltar no tempo (`RewindBuffer`): depois de um salto, limpa e captura; senão
   `after_step` (snapshot a cada N passos). No modo Editor o padrão é 120 snapshots × 30 passos.
7. Eventos `game.error` viram `tracing::warn!`.
8. `EventHub::publish_step(eventos, passo, tempo)`: cada assinante recebe os eventos cujo tipo
   casa com um dos seus prefixos e um `tick` a cada `tick_a_cada` passos (com o `dt` simulado
   desde o tick anterior dele). A fila de cada assinante é limitada (`CAPACIDADE_FILA` = 8192):
   cliente lento perde eventos (contados), a simulação nunca espera.
9. `write_shm()`: se a memória compartilhada estiver ativa (depois do primeiro
   `OpenSharedMemory` ou com `EngineConfig::memoria_compartilhada`), reescreve
   `<projeto>/.evengia/shm/particles.bin`.

No fim, a engine publica o quadro do passo ([§12.2](#122-quadro-publicado)). O histórico de voltar no
tempo e os saves copiam o estado no passo e serializam fora dele (`EstadoAdiado`, `world::Tarefa`).

### 4.3 `world::World::step` (`crates/world/src/world.rs`)

Ordem exata:

1. `climate.step(&mut sim, &clock)` — clima (ver [§10](#10-clima)).
2. `before_step` de cada extensão, em ordem.
3. `antes_da_fisica`, `sim.step()` — solver (ver 4.4) — e `depois_da_fisica` (a extensão `rigidos` liga os
   dois mundos aqui; [§17](#17-mundo-híbrido)).
4. `clock.advance(dt)`.
5. `on_step` de cada extensão, em ordem.
6. Reconstruções pedidas (`World::request_rebuild`).
7. Montagem dos eventos do passo, nesta ordem: eventos do clima (`climate.rain_start`,
   `climate.rain_stop`, `climate.ignition`), eventos físicos do `Sim` (`physics.impact`,
   `physics.break`, `physics.ignition`, `physics.extinguish`, `physics.phase_change`,
   `physics.splash`, com o `SimEvent` original em `WorldEvent::fisica`) e os pendentes (emitidos
   por extensões e por `apply_input`: jogo, `input.action`, `var.changed`...). Todos recebem o
   passo e o tempo.
8. `prune_particles`: tira do mapa das entidades as partículas mortas ou que mudaram de dono.
9. `on_events(eventos)` de cada extensão.
10. Registro (`EventLog`, padrão 600 passos com evento) e `World::events`.
11. `process_requests`: snapshots pedidos de dentro dos ganchos primeiro, depois a última
    restauração pedida (é assim que checkpoint e renascimento funcionam).

Durante um gancho, a extensão corrente sai da lista (no lugar fica uma `Vaga`), então ela recebe
`&mut World` inteiro e ainda acessa as outras por `World::extension`/`with_extension`.

**Ordem das extensões.** O `World` instala primeiro as padrão (`world::ext`, cada uma desligável
em `DefaultExtensions`), depois as de `WorldOptions::extensoes`. A `api` (`build_world`) passa
`GameRuntime`, `ApiExtension`, `NavExtension` (se `EngineConfig::navegacao` for `Some`, o padrão)
e as extras do `EngineConfig`:

| # | Nome (blob no snapshot) | Tipo | `before_step` | `on_step` | `on_input` | `on_events` |
| --- | --- | --- | --- | --- | --- | --- |
| 1 | `materiais` | `world::MaterialsExtension` | — | transições de material (`TransitionEngine::apply`); com recarga a quente, recarrega a biblioteca periodicamente | — | — |
| 2 | `assets` | `world::AssetsExtension` | — | drena o observador de arquivos e reconstrói entidades cujo asset mudou | — | — |
| 3 | `corpos` | `world::BodiesExtension` | lê as ações (`world.acoes`) e roda os controladores dos corpos (equilíbrio, marcha, músculos) | sensores, rosto, eventos `body.step` e `body.fell` | `InputEvent::Musculos` → excitações | enfileira `anim.play`, `anim.stop`, `face.expression`, `dialog.line` |
| 4 | `rigidos` | `world::ext::rigidos` | — (usa `antes_da_fisica` e `depois_da_fisica`) | poses, animação, eventos | ações de personagem e veículo, comandos `rigidos.*` | rosto: `face.expression`, `dialog.line` |
| 5 | `lod` | `world::LodExtension` | — | focos → plano de níveis, transições, passo dos `Sim` reduzidos, avanço do agregado, streaming para disco | — | — |
| 6 | `jogo` | `game::GameRuntime` | — | regras de jogo (4.5) | ação `interagir` e eventos `jogo.*` | — |
| 7 | `api` | `api::ext::ApiExtension` | — | — | comandos `api.camera`, `api.despawn`, `api.mover`, `api.eras` | — |
| 8 | `nav` | `api::navegacao::NavExtension` | — | atualiza a navegação pelas mudanças do `Sim` e locomove os agentes | ações `andar_ate`, `mover`, `olhar`, `pular`, `atacar`, `selecionar_slot`, `trocar_maos` | acompanha entidades criadas (`entity.spawned`) |
| 9+ | extras | `EngineConfig::extensoes` / `fabrica_extensoes` | — | — | — | — |

O clima não é extensão: é campo do `World` e roda antes de todas.

### 4.4 `sim_core::Sim::step` (`crates/sim-core/src/sim.rs`, `solver/mod.rs`)

`Sim::step` chama `solver::step` (= `step_observed` com observador vazio; `Sim::step_observed`
deixa quem mede o tempo de fora ver o início de cada `StepPhase`). Padrões de `SimConfig`:
`dt = 1/60 s`, `substeps = 8`, `iterations = 1`, `collision_iterations = 1`,
`adaptive_substeps = true`, `max_substeps = 32`, `thermal = true`, `sono = true`. Ilhas dormindo não
entram em nenhuma das fases abaixo, e um corpo pode ter subpassos próprios (`definir_subpassos`).

1. **Begin**: limpa `sim.events`; `ensure_topology` (recolore o grafo de restrições se a
   topologia mudou — coloração gulosa determinística); alvos cinemáticos e explosões
   (`ForceField::Blast`); classes das partículas; escolha dos subpassos (CFL adaptativo).
2. **Por subpasso** (`h = dt / n_sub`):
   1. **Predict**: forças aerodinâmicas e predição (gravidade, empuxo de gás, vento, arrasto).
   2. **Grid**: grade espacial (counting sort) e listas de vizinhos, refeitas no primeiro
      subpasso ou quando alguma partícula andou além da folga.
   3. Para cada uma das `iterations`:
      - **Constraints**: restrições por cor (distância, volume, ângulo, pino); nas iterações
        extras (além de `collision_iterations`) só as rígidas, salvo `soft_extra_iterations`;
      - **Contacts** (só nas primeiras `collision_iterations`): contatos partícula-partícula por
        *gather* e colisores; **Fluid**: PBF dos líquidos (se houver líquido);
      - **Shape**: shape matching (+ fratura);
      - **Muscles**: músculos por cor.
   4. **Velocities**: velocidades (restituição, XSPH, limite de velocidade).
3. **Thermal** (uma vez por passo, se `config.thermal`): difusão de calor e umidade.
4. **End**: alvos cinemáticos, acordar, fratura dos grupos, eventos, limites do mundo
   (partículas fora de `bounds` saem) e compactação periódica de restrições quebradas.

Fases "por partícula" são *gathers* (cada partícula lê o estado anterior e acumula em ordem
fixa), por isso rodam em paralelo com `rayon` sem mudar o resultado; abaixo de 1000 itens
(fases pesadas) ou 4000 (leves) rodam em sequência.

### 4.5 Runtime de jogo (`crates/game/src/runtime/mod.rs`)

`GameRuntime` é a extensão `jogo`. No `on_step` (depois da física e das extensões padrão):

renascimento pendente → mortes → movimento simples → empurrões → peças que deslizam → sensores →
sobrevivência → inimigos → combate → corridas → sons de passo → gatilhos → checkpoints → regras →
spawns → objetivos → vitória/derrota → máquinas → roteiros → diálogo → música.

Os efeitos usam a mesma API que a IA e o ModBridge (variáveis, operações de cena, ações nomeadas,
mover/criar/remover entidades). Checkpoints usam `World::request_snapshot`/`request_restore`
(snapshot nomeado `jogo:checkpoint:<id>`, processado no fim do passo). Eventos em
[FORMATOS.md §5.3](FORMATOS.md#53-eventos-emitidos).

### 4.6 Para onde vão os eventos

- **Extensões**: `on_events` no mesmo passo (o que fizerem vai para o próprio estado e vale no
  passo seguinte).
- **Assinantes em processo**: `Engine::subscribe`/`EngineHandle::subscribe` (`EventHub`).
- **gRPC**: `Events.Subscribe` (fluxo de `GameEvent`) com prefixos e `tick_a_cada`; é assim que o
  host C# recebe `OnTick`/`OnEvent`.
- **Memória compartilhada**: não leva eventos, só o estado das partículas (posição, temperatura,
  material) — ver CONTRACTS §8.2 e `crates/api/src/shm.rs`.
- **Eventos avulsos da engine** (`EngineEvent::custom`, origem `engine`): `game.start`/
  `game.stop` ao tocar/pausar, entre outros.

## 5. Entradas: o único caminho de mudança

Tudo que muda o mundo vivo vira um `world::InputEvent` (`crates/world/src/replay.rs`), aplicado
por `Engine::apply_input` → `World::apply_input` e gravado no replay e no anel de voltar no tempo
(`Engine::record_input`) com o passo em que foi aplicado (antes do `step`):

| Variante | Efeito em `World::apply_input` | Quem trata depois |
| --- | --- | --- |
| `Acao { entidade, acao, valor, eixo, params }` | guarda o `ActionState` em `world.acoes`; evento `input.action` | `corpos` (controladores), `jogo` (`interagir`), `nav` (locomoção) |
| `Musculos { entidade, ativacoes }` | ativação dos músculos do corpo (0..1) | `corpos` |
| `Cena { op_json }` | `SceneOp::from_json` + `apply_scene_op` (cena viva) | — |
| `Jogo { tipo, origem, alvo, dados }` | evento pendente (`tipo` sem ponto vira `game.<tipo>`) | `jogo` (`jogo.*`), `api` (`api.*`), `rigidos` (`rigidos.*`) |
| `Variavel { nome, valor }` | define/apaga variável; evento `var.changed` | — |
| `Sistema { dt_ms }` | troca o passo da simulação (governador) | — |

Depois de aplicada, a entrada passa às extensões em ordem até uma consumir (`on_input` → `true`).

- **Cena autoral × mundo vivo**: `Engine::apply_ops` aplica cada `SceneOp` no `SceneEditor`
  (cena autoral, com desfazer/refazer e histórico por autor `Author`) e, como
  `InputEvent::Cena`, no mundo vivo. `undo`/`redo` reaplicam no mundo vivo a operação
  equivalente.
- **Comandos sem operação de cena** (câmera ativa com transição, tirar/mover entidade só no mundo
  vivo, eras) viajam como `InputEvent::Jogo { tipo: "api.*" }` e são executados pela
  `ApiExtension` (`Engine::api_command`).
- **Locomoção** (`api::navegacao`): ações nomeadas tratadas pela extensão `nav`.
- **Scripts C#, MCP, editor, IA**: chamam a `api`, que gera as entradas acima; por isso os efeitos
  deles entram no replay.

## 6. Snapshot, replay, voltar no tempo e linha do tempo

- **Snapshot** (`crates/world/src/snapshot.rs`, `*.evsnap`): contêiner `EVSN` com
  `SnapshotHeader` legível sem descomprimir e corpo postcard + zstd (`SnapshotData`): `Sim`
  inteiro (a grade e o cache do solver não vão), materiais, variáveis, relógio, clima, entidades
  vivas, definições, câmeras, ações correntes e blobs nomeados das extensões (`save_state`/
  `load_state`: `materiais`, `assets`, `corpos`, `lod`, `jogo`, `nav`...), mais os snapshots
  nomeados em memória (`mundo.checkpoints`). Cena autoral e seção de jogo vão como texto RON.
  `World::from_snapshot` reabre sem os arquivos da cena; `World::restore` volta ao estado e chama
  `on_restore`. Pela `api`: `Engine::save_snapshot`/`load_snapshot`, em
  `<projeto>/.evengia/snapshots`.
- **Replay** (`crates/world/src/replay.rs`, `*.evreplay`): contêiner `EVRP` com `ReplayHeader`
  (seed, caminho e hash blake3 da cena, passo inicial, passos, hash final, versão da engine) e
  `ReplayData` (snapshot inicial opcional, entradas por passo, hashes de verificação a cada N
  passos, e o motor CPU ou GPU em que foi gravado). `ReplayRecorder` grava; `ReplayPlayer` reproduz e para na primeira divergência
  apontando o passo. Pela `api`: `start_replay_recording`/`stop_replay_recording`/`play_replay`,
  em `<projeto>/.evengia/replays`.
- **Voltar no tempo** (`RewindBuffer`): anel de snapshots (um a cada `a_cada` passos) + entradas
  aplicadas desde o mais antigo; voltar = restaurar o anterior mais próximo e simular de novo com
  as mesmas entradas até o passo pedido. `Engine::rewind` recusa durante gravação de replay e
  quando o anel está desligado ("voltar no tempo está desligado nesta sessão (modo editor
  liga)").
- **Linha do tempo das eras** (`crates/world/src/timeline.rs`): `<projeto>/.evengia/eras/
  timeline.ron` + `<nome>.evsnap` por era; o editor reabre qualquer ponto (`Engine::open_era`).

## 7. Determinismo

Regras (CONTRACTS §2, CLAUDE.md): sem `HashMap`/`HashSet` com iteração que afete o resultado
(`BTreeMap`, `Vec` ordenado ou `IndexMap`); sem relógio do sistema na simulação; todo sorteio sai
de `sim_core::DetRng`; paralelismo só onde a ordem das somas é fixa.

Como o código cumpre:

- **`DetRng`** (`crates/sim-core/src/rng.rs`): xoshiro256** semeado por SplitMix64, serializável
  (vai no snapshot) e com o estado no hash. O `Sim` nasce com `DetRng::new(config.seed)`; o
  clima, o `lod` e o jogo têm os seus (também no snapshot).
- **Hash do estado**: `Sim::state_hash` é FNV-1a de 64 bits (`sim_core::hash::StateHasher`) sobre
  os bits exatos de passo, tempo, gerador, partículas (posição, velocidade, posição anterior,
  massa, raio, temperatura, umidade, combustível, dano, material, fase, corpo, marcadores),
  restrições, músculos, rotações de grupos e alvos cinemáticos. `World::state_hash` é blake3 de:
  hash do `Sim`, variáveis, tempo do relógio, clima, ações, número de entidades, snapshots
  nomeados e o `state_hash` de cada extensão que o fornece. Replays e o `HeadlessPool` comparam
  esse hash.
- **Paralelismo**: gathers em ordem fixa no solver (ver 4.4); o exemplo `determinismo` compara 1
  thread do rayon contra todas. O `HeadlessPool` roda cada mundo num pool de 1 thread.
- **Passo fixo**: `sim.dt`; o tempo real só decide quantos passos dar (`due_steps`).
- **Entradas**: só por `InputEvent`, gravadas com o passo (ver [§5](#5-entradas-o-único-caminho-de-mudança)).
  Os scripts rodam num ponto fixo do passo, e o que eles mudam entra como entrada gravada; reproduzir o replay não
  os executa.
- **Recarga a quente** (observadores de arquivo de materiais e assets) fica desligada fora do
  Editor (`WorldOptions::recarga_a_quente`), para replays não dependerem do disco mudar.
- **Motor como estado**: a medição de CPU × GPU usa o relógio uma vez, ao abrir a cena; o resultado vira
  estado e vai no snapshot e no replay.
- **Trabalho paralelo** (`world::Tarefa`): o resultado entra num passo marcado na hora do pedido; se não
  estiver pronto, o passo espera.
- **Física rígida**: Rapier com `enhanced-determinism`; ids nunca reaproveitados e eventos ordenados.
- **CPU × GPU** (`crates/sim-core/src/gpu/mod.rs`): mesmo algoritmo e ordem de soma (só atomics
  inteiros); na mesma máquina e driver o resultado da GPU é idêntico entre execuções, mas difere
  da CPU pelo arredondamento de funções transcendentais e FMA (~1e-7 m, crescendo com o caos da
  cena; exemplo `gpu_vs_cpu`). A leitura da GPU tem atraso fixo de um passo.

O relógio de parede aparece só fora da simulação: métricas de tempo de passo, prazos de rede,
`EraEntry::gravado_em_ms` da linha do tempo.

## 8. Threads e processos

| Thread / processo | Onde | Papel |
| --- | --- | --- |
| `evengia-simulacao` | `api::handle` | Laço de tempo real do `EngineHandle`; um `parking_lot::Mutex<Engine>` protege a engine |
| Thread da janela (`eframe`/winit + wgpu) | `editor`, `runtime` | Laço de quadros, interface, extração do quadro publicado e render; nunca espera o passo |
| Threads chamadoras | editor, servidor gRPC, MCP | `EngineHandle::with`/`with_mut` (síncrono, com o lock); `call`/`call_mut` (assíncrono: `try_lock` ou `tokio::task::spawn_blocking`) |
| `evengia-grpc` + runtime tokio `evengia-grpc-rt` (2 workers) | `api::grpc::GrpcServer` | Servidor tonic; desligamento gracioso de até 2 s |
| Pool global do rayon | `sim-core` (solver), `generators`, `import`, `render`, `agents` | Laços por partícula/item quando passam do limiar |
| Raias do `HeadlessPool` | `api::headless` | Um pool rayon de 1 thread por raia (padrão: uma por núcleo, no máximo uma por mundo), cada um com uma fatia fixa dos mundos; evita paralelismo aninhado |
| `evengia-scripthost-saida` | `api::scripts` | Lê stdout/stderr do host C# e repassa aos logs |
| Processo `evengia-scripthost` (.NET) | `scripting/` | Só em depuração (`EVENGIA_SCRIPTS=processo`): processo separado, com `--engine <endereço> --scripts <projeto>/scripts --parent-pid <pid>`; despacha ticks/eventos numa única thread e compila fora dela |
| `evengia-audio` / `evengia-audio-nulo` | `audio::engine` | Saída real (cpal) ou nula |
| `evengia-watcher` | `import::database` | Observador de arquivos dos assets (notify + debounce) |
| Runtime tokio do MCP | `mcp`, `cli` (`evengia-mcp`) | stdio ou HTTP (axum); engine headless aberta sob demanda |
| Runtime próprio do estúdio | `estudio::servico` | Conversa com o motor e ferramentas; a tela só lê a `Visao` |
| `evengia-abertura`, `evengia-troca-de-cena`, `evengia-prints`, `evengia-reserva-ia` | `runtime` | Abrir o jogo e trocar de cena com tela de carregamento; gravar prints; reservar memória no motor-llm |
| `evengia-controle` | `runtime::controle` | Canal de controle do jogo aberto |
| Processo `evengia-runtime` | `mcp::jogo`, editor | O jogo de verdade, aberto e comandado de fora |
| Processo Blender | `blender::sessao` | Oculto ou com janela, comandado pelo add-on |
| `evengia-ferramentas`, `evengia-claude-mcp-add` | `editor::ferramentas` | Detecção de Blender/MPFB/OpenSim/Claude Code e `claude mcp add` |

Desligar (`EngineHandle::shutdown`/último clone solto): para a thread de simulação, encerra o host
de scripts fora do lock (pede `sair`, espera 3 s, mata) e fecha a engine (salva replay em
gravação, fecha a memória compartilhada).

## 9. Níveis de detalhe (LOD) e streaming

`sim-lod` (`crates/sim-lod/src/lib.rs`) define três níveis por região (`LodLevel`):

- **Ativo**: partículas completas no `Sim` principal.
- **Reduzido**: vizinhas do mesmo material fundidas em partículas maiores (`ReducedRegion`), num
  `Sim` próprio que avança a cada `k` passos (`reduced_every`) com `dt × k`.
- **Agregado**: só números por região (`RegionSummary`: massa por material, energia, água,
  biomassa, temperatura, população, elevação, fogo), evoluindo no `AggregateWorld` por regras
  estatísticas com passo de dias a anos.

As trocas preservam massa por material, energia e a identidade dos corpos importantes
(conferido pelo `Ledger`). A política (`LodPolicy`) usa `active_radius`, `reduced_radius` e
`hysteresis`.

No mundo, a extensão `lod` (`crates/world/src/ext/lod.rs`) aplica isso numa `RegionGrid` alinhada
aos limites da simulação (colunas em 3D, faixas em 2D):

- **Focos**: câmera ativa, entidades com etiqueta `jogador`/`player` e focos extras
  (`World::lod_set_focus`).
- **Corpos com espécie** viram população no agregado e voltam como corpos novos; objetos com forma
  (assets ligados, corpos importantes) são preservados inteiros com o mesmo `BodyId`.
- Os `Sim` reduzidos recebem as transições de material (motor próprio por região) e a
  temperatura do clima da região.
- **Streaming**: regiões agregadas longe dos focos vão para o disco em
  `<projeto>/.evengia/regioes/<cena>/<instância>/region_<x>_<y>_<z>.evreg` (`EVRG` + versão +
  tamanho + postcard/zstd; sem projeto, numa área de memória) e voltam quando os focos se
  aproximam, alcançando o tempo do mundo.
- Tudo (níveis, reduzidas, agregado, população pendente, regiões em disco embutidas no blob,
  sorteios) vai no snapshot e no hash.

`nav` usa a mesma `RegionGrid` e lê os resumos das regiões agregadas para rotas hierárquicas.

## 10. Clima

`world::Climate` (`crates/world/src/climate.rs`) é uma grade grossa (células de 16–32 m) com
temperatura do ar, vapor, água de nuvem, pressão, cobertura, precipitação e vento. Roda no começo
de cada `World::step`, antes das extensões:

1. temperatura do ar relaxa para o ciclo diurno/sazonal (ou curvas da cena), atenuada pelas
   nuvens;
2. pressão a partir da temperatura; vento = predominante + rajadas + gradiente + ventos regionais;
3. vapor e nuvem transportados pelo vento (semi-Lagrangiano), condensação;
4. nuvens da cena derivam e chovem;
5. água parada aquecida evapora (partícula removida, vapor devolvido);
6. o ar relaxa a temperatura das partículas de superfície;
7. o vento vira `SimConfig::wind` e `ForceField::Wind` por região.

A cada passo, a chuva vira partículas de água sobre a área ativa, nascentes brotam líquido e
ignições disparam. Processos lentos andam no tempo do mundo (com a aceleração do relógio
`WorldClock`); o que cria ou move matéria anda no tempo da simulação. Sorteios com o `DetRng` do
clima. Eventos: `climate.rain_start`, `climate.rain_stop`, `climate.ignition`.

## 11. Eras

`World::fast_forward_era` (`crates/world/src/eras.rs`, opções `EraOptions`) avança anos sem
simular cada partícula: blocos de `passo_dias` (padrão 30), clima em passos de
`passo_clima_horas` (padrão 6), mundo agregado do `lod` com o clima de cada bloco. Na primeira
chamada o `lod` leva tudo ao agregado (`on_fast_forward`) e as trocas de nível ficam suspensas. A
cada `amostrar_a_cada_anos` (padrão 10) uma região sobe ao nível ativo por `passos_por_amostra`
passos (padrão 60) para recalibrar o modelo agregado. Com uma `Timeline`, grava um snapshot por
era (`gravar_a_cada_anos`). No fim, o próximo passo normal traz o detalhe de volta perto dos
focos. Pela `api`, eras viajam como o comando `api.eras` (entram no replay); `Engine::fast_forward`
e `Simulation.FastForward` no gRPC.

## 12. GPU, quadro publicado e render

### 12.1 Solver na GPU

`sim_core::gpu` roda em compute shaders WGSL (`crates/sim-core/src/gpu/*.wgsl`) o mesmo algoritmo da
CPU. Cada `Sim` tem o próprio `GpuSolver`:

- buffers permanentes; só vai para a placa o que mudou desde o último envio, e a coloração só é refeita
  quando a topologia muda;
- cada `step` aplica o passo lançado na chamada anterior e lança o próximo, então a CPU não espera a
  placa e o atraso é sempre de um passo;
- ao abrir a cena, `Sim::escolher_motor` mede alguns passos em cada motor, em cópias, e fica com o mais
  rápido; se a placa também desenha, a GPU só vence com folga. A medida fica guardada na máquina.
  `EVENGIA_SIM_GPU=0` força a CPU e `1`, a GPU. Se a GPU falhar em jogo, a simulação passa para a CPU com
  registro no log e o evento `simulacao.motor_trocado`;
- dispositivo e fila são divididos com o render (`sim_core::gpu::Contexto`) quando a placa é a mesma, e as
  posições podem ser desenhadas direto do buffer do solver.

Ganho sobre a CPU: a medir (fase 11).

### 12.2 Quadro publicado

Ao fim de cada passo a `api` publica um `Arc<QuadroMundo>`; quem desenha, toca som ou mostra a interface
pega o último par (`EngineHandle::quadro()`) sem tocar na trava da engine. O que muda a cada passo vai em
vetores reaproveitados de um rodízio; o que muda pouco (materiais, terreno, entidades, grupos, conteúdo
fora do `Sim`) vai em `Versao<T>`, um `Arc` com número de revisão, trocado só quando o conteúdo muda. O
`alpha` de interpolação sai do próprio par. Campos e regras de uso em
[CONTRACTS.md §15](CONTRACTS.md#15-quadro-publicado).

### 12.3 Render

- `extract_quadro` transforma o par numa `RenderScene`, com cache por revisão (`ExtractCache`); o
  `Renderer` desenha na janela ou fora dela (`render_to_png`).
- Modelos com PBR, pele e formas de expressão na GPU, sprites, emissores, partículas, superfícies de
  líquido e solo, construções, sol com cascatas de sombra, pontos e holofotes, céu, pós.
- Qualidade `auto` ajusta a escala de resolução pelo tempo do quadro. A placa sai da classe e do modelo no
  nome (`render::placa`), já que o wgpu não informa memória nem velocidade.
- Câmeras de `world::camera` são avaliadas em `render::camera`. Visualizações de depuração: temperatura,
  umidade, tensão, vento, LOD.
- **Prints pela API**: `api::FrameCapture` é injetado por quem tem o render (editor, runtime,
  `cli`); sem ele `Media.Screenshot` responde `FAILED_PRECONDITION`.
- **Inferência de políticas na GPU**: `agents::gpu` (feature `gpu`, padrão).

## 13. Áudio

`crates/audio` só lê. `audio::SomDoQuadro` traduz os eventos do quadro publicado (físicos, `audio.*`,
`music.*`, `dialog.line`, `body.step`) em sons, com o ouvinte na câmera; o runtime ainda assina os eventos
de todos os passos, porque pode haver mais de um por quadro. Sons físicos e de regra são sintetizados de
forma determinística pela semente ou lidos de WAV e OGG. Mixer por canais (música, efeitos, vozes,
interface), música dinâmica por regras RON, falas com posição consultável. Saídas (`AudioEngine`):
dispositivo real (cpal), offline determinística e nula; sem dispositivo cai para a nula.

## 14. Scripts C#

- **No processo**: contrato em [`CONTRATO-SCRIPTS.md`](CONTRATO-SCRIPTS.md). O crate `scripts` traz os motores (C# por
  hostfxr, Lua por mlua, TypeScript por oxc e QuickJS-ng) e os registra na `api`, que os liga
  (`EngineHandle::iniciar_scripts`) nos modos Editor e Runtime e os roda no fim de `Engine::step_once`, com a engine em
  mãos. As funções são as do proto, pela tabela `api::scripts::tabela`, ligada às implementações do gRPC.
- **C#**: `evengia-scripthost.dll` (`scripting/src/Evengia.ScriptHost`) entra no processo por `InProcessHost`; o
  `Evengia.Sdk` troca só o transporte (`InProcessInvoker`). A engine o procura (`api::scripts::find_script_host`:
  `EVENGIA_SCRIPTHOST`; ao lado do executável atual ou na pasta acima; saída de compilação mais recente em
  `scripting/src/Evengia.ScriptHost/bin/*/net10.0/`).
- **Contenção no C#**: `ScriptInstrumenter` põe no IL, com Mono.Cecil, uma verificação por volta de laço e por entrada de
  método (`ScriptGuard`): é o que interrompe laço infinito e recursão sem fim.
- **Host separado** (depuração, `EVENGIA_SCRIPTS=processo`): o mesmo host como processo, por gRPC (`EngineSession`).
- **Compilação**: Roslyn compila todos os `.cs` de `<projeto>/scripts` (subpastas `bin`/`obj` e
  ocultas ignoradas), símbolos de pré-processador `EVENGIA` e `EVENGIA_SCRIPT`; cada versão num
  `AssemblyLoadContext` coletável. Ao salvar: debounce, recompila; se compilar, `OnStop` nas
  instâncias antigas e `OnStart` nas novas com o jogo rodando; se falhar, a versão anterior
  continua e os diagnósticos vão ao núcleo (`Scripts.ReportStatus`), onde o MCP os lê.
- **Ciclo de vida** (`Evengia.Sdk.IGameScript`): `OnStart`, `OnTick(ctx, dt)` (a cada N passos,
  `--tick-every`), `OnEvent` (tudo menos `tick`), `OnStop`; sempre na mesma thread e em sequência.
- **Conexão** do host separado (`EngineSession`): espera o núcleo com retentativa (250 ms a 5 s), assina
  `Events.Subscribe`, reconecta se cair; scripts rodam só enquanto há conexão. Com
  `--parent-pid`, encerra quando a engine termina.
- **Jogo exportado**: a pasta de scripts leva só `jogo.scripts.dll`, compilada com `--compilar`; o host a
  carrega sem compilar.
- **Janela**: entrada e telas (`Input`, `Ui`) vêm de quem tem a janela, por `api::PonteJogo`. Comandos de jogo
  (`Gameplay.Command`) viram eventos `jogo.*`, que passam pelas regras e ficam no replay.
- **Leitura em massa**: `SharedMemoryReader` lê `<projeto>/.evengia/shm/particles.bin` (seqlock).

## 15. MCP, IA, Blender, exportação e ModBridge

- **MCP** (`crates/mcp`): servidor JSON-RPC por stdio ou Streamable HTTP em 127.0.0.1. `mcp::launcher` faz
  ponte com o editor aberto ou abre a engine sem janela. Toda ferramenta passa pelo mesmo caminho
  (permissão, confirmação, esquema, execução, histórico), venha do Claude Code ou do agente em processo
  (`mcp::Catalogo`). Detalhes em [MCP.md](MCP.md).
- **Canal de controle** (`runtime::controle`): o `mcp` e o editor abrem o `evengia-runtime` de verdade e o
  comandam por TCP em 127.0.0.1, uma mensagem JSON por linha, com chave por sessão passada só pelo
  ambiente. O jogo exportado nunca abre o canal.
- **Estúdio** (`crates/estudio`) e **motor** (`crates/motor`): o agente do chat e o cliente do motor-llm.
  Orçamento, autorização e critério de pronto em [IA.md §10](IA.md#10-ia-de-linguagem-e-geração-o-motor-llm).
- **Blender** (`crates/blender` + `tools/evengia-blender`): o add-on GPL roda no processo do Blender e recebe
  operações em JSON; serve à importação de FBX, OBJ e `.blend`, à IA e ao "Abrir no Blender".
- **Exportação** (`crates/exportar`): copia o `evengia-runtime`, troca nome, versão e ícone no executável,
  empacota os dados e grava o manifesto `jogo.ron`, pelo qual o runtime se reconhece como jogo exportado.
- **IA** (`crates/agents`): ambientes (`pendulo`, `carrinho`, `criatura`, `humano`), lotes
  (`VecEnv`, com buffers `EVAG` em arquivo mapeado), neuroevolução/ES, genoma e eras, ONNX,
  inferência em lote CPU/GPU, extensão de política no jogo (`PolicyExtension`, instalada pelos
  executáveis com `agents::politicas::fabrica()` na fábrica de extensões do `EngineConfig`), teste automático de fases
  (`playtest`), construção assistida (`builder`) e experimentos em segundo plano (`experimentos`),
  esses três com a feature `construcao`. Python por `agents-py` (`evengia_gym`).
- **ModBridge**: adaptador nativo na `api` (`crates/api/src/modbridge/`, CONTRACTS §8):
  `api::ModBridgeServer` serve `proto/modbridge/v1/control.proto` (protocolo 1.9) dentro do
  processo da engine, em `127.0.0.1:47910` (só loopback; `EVENGIA_MODBRIDGE` muda o endereço), numa thread própria com runtime tokio. Uma sessão (`evengia-1`); jogador,
  companheiro e NPC por etiquetas; movimento e navegação pela extensão `nav`; percepção pelos
  sentidos do `world`; tudo que muda o mundo passa pela `api::Engine`. Capacidades extras
  `sim.batch_agents`, `sim.snapshot`, `sim.fast_forward` e `sim.genome` apontam para a API gRPC da
  engine. Detalhes em `docs/IA.md` §13.

  Os executáveis sobem o adaptador com `--modbridge [endereço]` (`evengia-runtime`,
  `evengia-editor`, `evengia servidor`), com `EVENGIA_MODBRIDGE` definida ou com
  `configuracoes: {"modbridge": true}` no projeto (`api::modbridge::start_requested`); o exemplo
  `modbridge_ponte` sobe uma cena de demonstração e, com `--ping`, confere um adaptador no ar.

  > **Alpha**: o adaptador em si (capacidades não declaradas respondem `UNIMPLEMENTED`).

## 16. Formatos versionados e migração

Todo formato tem versão e leitura com conferência. Os números atuais e o que acontece com cada arquivo
antigo estão em [FORMATOS.md §2](FORMATOS.md#2-versões); aqui, onde isso mora no código.

| Formato | Arquivo | Versão (constante) | Migração / leitura |
| --- | --- | --- | --- |
| Manifesto do projeto | `projeto.evengia.ron` | `world::project::MANIFEST_FORMAT_VERSION` | `Project::open` avisa (`AvisoDeVersao`); `Project::migrate` reescreve com cópia de segurança |
| Cena / prefab | `*.scene.ron`, `*.prefab.ron` | `world::SCENE_FORMAT_VERSION` | `scene::io` (`migrate`, `migrate_scene_text`) |
| Snapshot | `*.evsnap` (`EVSN`) | `world::snapshot::SNAPSHOT_FORMAT_VERSION` (+ `sim_core::SIM_FORMAT_VERSION`) | outra versão, do contêiner ou da simulação: erro claro (`Snapshot::incompatibilidade`), arquivo preservado |
| Replay | `*.evreplay` (`EVRP`) | `world::replay::REPLAY_FORMAT_VERSION` | só a versão atual |
| Linha do tempo | `.evengia/eras/timeline.ron` | `world::timeline::TIMELINE_FORMAT_VERSION` | — |
| Pacote | `*.evpack` (zip + `evpack.ron`) | `world::project::pack::PACK_FORMAT_VERSION` | `unpack` |
| Material | `*.material.ron` | `materials::MATERIAL_FORMAT_VERSION` | `format::migrate_v0`, `migrate_material_text` |
| Regras de transição | `*.rules.ron` | `materials::rules::RULES_FORMAT_VERSION` | — |
| Composto | `*.composite.ron` | `materials::composite::COMPOSITE_FORMAT_VERSION` | — |
| Corpo | `*.body.ron` | `bodies::BODY_FORMAT_VERSION` | `bodies::file::migrate_body` |
| Clipe de animação | — | `bodies::anim::CLIP_FORMAT_VERSION` | — |
| Geradores / SDF / worldgen | `*.gen.ron`, `*.sdf.ron` | `generators::GENERATOR_FORMAT_VERSION`, `WORLDGEN_FORMAT_VERSION` | `generators::spec::migrate_version` |
| Asset de partículas / cache | `<projeto>/.evengia/cache/particles/<blake3>.evpart` (`EVPA`) | `generators::ASSET_FORMAT_VERSION`, `import::database::CACHE_FORMAT_VERSION`, `IMPORTER_VERSION` | cache inválido é descartado e refeito |
| Modelo com malha em cache | `<projeto>/.evengia/cache/modelos/<blake3>.evmodelo` | `visual::VERSAO_FORMATO`, `import::modelo::VERSAO_IMPORTADOR` | refeito |
| Aparência de modelo | `*.visual.ron` | `visual::arquivo::VERSAO_VISUAL` | — |
| Procedência | `assets/procedencia.ron` | `exportar::procedencia` | — |
| Jogo exportado | `jogo.ron` | `exportar::VERSAO_MANIFESTO` | — |
| Partida gravada | `*.partida.ron` | `exemplos_verif::partida::VERSAO_PARTIDA` | — |
| Região em disco | `region_<x>_<y>_<z>.evreg` (`EVRG`) | `sim_lod::REGION_FORMAT_VERSION` | `sim_lod::store::migrate_region` |
| UI | `*.ui.ron` | `ui::format::UI_FORMAT_VERSION` | `ui::validate` (leitura com migração) |
| Controles | `controles.ron` (projeto e jogador) | `game::input::CONTROLES_VERSAO` | `migrar_controles`, `migrar_jogador` |
| Música | `musica.rules.ron` | `audio::musica::VERSAO_REGRAS_MUSICA` | `MusicRules::migrar` |
| Custos de navegação | — | `nav::costs::CUSTOS_FORMAT_VERSION` | — |
| Permissões do MCP | `.evengia/mcp-permissoes.ron` | `mcp::permissions::VERSAO_PERMISSOES` | `permissions::migrar` |
| Estado das extensões no snapshot | blobs `jogo`, `corpos`, `lod`... | `game::runtime::VERSAO_ESTADO`, `BLOB_VERSION` em `ext/corpos.rs` e `ext/lod.rs` | `load_state` recusa versão desconhecida; o do `jogo` (2) lê o 1 |
| Memória compartilhada | `.evengia/shm/particles.bin` (`EVSM`) | `api::shm::SHM_LAYOUT_VERSION` | leitor confere a versão |
| Buffers de agentes | arquivo mapeado (`EVAG`) | `agents::shm::SHM_VERSION` | — |
| API | — | `api::API_VERSION` | — |

Contêiner binário comum do `world` (`crates/world/src/format.rs`): mágica (4 bytes) | versão u32
LE | tamanho do cabeçalho u32 LE | cabeçalho postcard | corpo zstd(postcard). RON é escrito com
`\n` em qualquer sistema e quatro espaços.

## 17. Mundo híbrido

A extensão `rigidos` (`crates/world/src/ext/rigidos/`) mantém um `rigid::MundoRigido` ao lado do `Sim`, no
mesmo `dt`, para as entidades `Modelo` e `Sprite`.

1. **Antes do passo das partículas**: entram e saem corpos; terreno, construções e partículas sólidas
   perto de quem se move viram colisores rígidos (um por célula de 1 m, refeito só onde mudou); cada
   corpo que se move vira `ColisorMovel` no `Sim`. Malha côncava (caneca, tanque, funil) entra por campo de
   distância, com cache.
2. **Passo do `Sim`**.
3. **Depois**: o impulso das partículas, com empuxo e arrasto, é somado aos corpos; andam personagens,
   veículos e o Rapier; o peso dos corpos volta às partículas; saem eventos, animação e encaixes.

A física é dona da pose; `LiveEntity::transform` recebe o resultado. Mudar `transform` por fora teleporta um
corpo dinâmico, estático ou personagem, e conduz um cinemático até lá, empurrando os outros. Poses,
matrizes de pele e pesos do rosto vão para o quadro em `publicar`. Um corpo longe dos focos e fora das
regiões ativas fica suspenso, a não ser que esteja agindo ou tenha `sempre_ativo`.

Construções e outros corpos grandes entram no `Sim` em fatias por passo (`world::entrada`): até a última, as
partículas ficam inertes, e o render desenha a entidade pelo estado guardado.
