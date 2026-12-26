# IA na Evengia

Há duas IAs na Evengia. A de **linguagem e geração** (conversa, imagem, 3D, voz, música, efeitos) passa
toda pelo motor-llm, um programa separado, e move o agente que cria jogos: [§10](#10-ia-de-linguagem-e-geração-o-motor-llm).
A de **corpos e fases** é nativa e local: agentes que aprendem a mover corpos com músculos por
neuroevolução e estratégia de evolução, sem Python; políticas exportadas em ONNX e executadas
dentro da engine (CPU ou GPU); genoma, cultura e seleção nas eras; um ambiente Gym para quem
quiser treinar em Python; e o teste automático de fases.

| Peça | Onde | Estado |
| --- | --- | --- |
| Interface de agente, ambientes, neuroevolução, ES, ONNX, GPU, políticas no jogo, eras | crate `agents` (`crates/agents`) | Pronto, com exemplos executáveis; políticas no jogo instaladas nos executáveis (`evengia-runtime`, `evengia-editor`, `evengia`, `evengia-mcp`; ver §8.2) |
| Ambiente Gym em Python | crate `agents-py` → módulo `evengia_gym` | Pronto |
| Cliente do motor-llm | crate `motor` (`agents::llm` é reexportação de `motor::llm`) | **Beta**; o motor é externo e opcional |
| Agente que cria jogos (chat do editor) | crate `estudio` | **Beta**: escrito e testado com motor simulado; não executado com o motor de verdade |
| Teste automático de fases (*playtest*) | `agents::playtest` (feature `construcao`, padrão) | Pronto, com exemplos, a aba "Teste de fase" do editor e a ferramenta MCP; `evengia playtest` em **beta** (ver §14) |
| Construção assistida (motor-llm ou planejador local por regras) | `agents::builder` (feature `construcao`, padrão) | Pronto, com exemplos, a aba "Construção por IA" do editor e as ferramentas MCP (ver §14) |
| Locomoção dos corpos | `bodies::AnimatedLocomotion` (controlador `marcha_animada`) e `bodies::GaitController` + política residual (`marcha`, `ia:`) | `marcha_animada` (assistida por animação) pronta e padrão do jogador; marcha treinada por músculos em **alpha** ([IA-LOCOMOCAO.md](IA-LOCOMOCAO.md)) |
| Adaptador nativo do ModBridge | `api::modbridge` (crate `api`) | **Alpha**; sobe nos executáveis com `--modbridge`, `EVENGIA_MODBRIDGE` ou `configuracoes.modbridge` (ver §13) |

Contratos: `docs/CONTRACTS.md` §1 (módulos), §8 (ModBridge), §11 (motor-llm), §12 (portas).

---

## 1. O crate `agents`

### 1.1 Módulos

| Módulo | Conteúdo principal |
| --- | --- |
| `env` | `AgentEnv` (trait no estilo Gym), `ObservationSpec`, `ActionSpec`, `StepOutcome`, `StepResult`, `run_episode`, `mean_return`, `EpisodeBuffers` |
| `envs` | Ambientes nativos (`Pendulo`, `Carrinho`, `CorpoEnv` = `Criatura`/`Humano`) e o registro por nome (`make`, `register`, `registered`) |
| `vec_env` | `VecEnv`: N instâncias em paralelo (rayon), reinício automático, buffers planos |
| `shm` | `SharedBuffers`: os buffers do `VecEnv` num arquivo mapeado, layout `EVAG` v1 |
| `policy` | `Mlp`: perceptron multicamadas denso, parâmetros num vetor plano, passo único e em lote |
| `neuro` | `Population`: neuroevolução (seleção, cruzamento, mutação gaussiana, especiação opcional, checkpoints) |
| `es` | `EvolutionStrategy` (OpenAI-ES antitética, Adam ou SGD com momento) e `refine` (aprendizado durante a vida) |
| `selection` | `Selection::{Tournament, Truncation}`, `select`, ranking (NaN conta como pior) |
| `pool` | `WorldPool` e `EnvPool`: mundos e ambientes em paralelo para treino headless |
| `corpo` | `CorpoAgente`, `CorpoConfig`, `ModoAcao`, `CpgConfig`: observação e ação de um corpo do `world` |
| `onnx` | Exportar e importar políticas em `.onnx` |
| `politicas` | `PolicyExtension` (extensão do mundo `"politicas"`), `save_policy`/`load_policy`, `Inferencia` |
| `gpu` (feature `gpu`) | `BatchInference` e `BatchPolicy`: inferência em lote na GPU (wgpu 30, WGSL) com recuo para a CPU |
| `genome`, `culture`, `eras` | Genoma (corpo + política inicial), memória cultural, seleção e reprodução nas eras (`PopulationHost`, `era_step`) |
| `eras_mundo` | `PopulacaoGenetica`: genomas de uma espécie do mundo agregado |
| `llm` (feature `llm`) | Reexportação de `motor::llm`: `MotorLlm` e `MotorLlmBloqueante` |
| `playtest` (feature `construcao`) | Teste automático de fases: agentes jogam uma fase em headless e geram um relatório |
| `builder` (feature `construcao`) | Construção assistida por IA: pedido em texto → rascunho de fase (`construir`), aplicação com autor `ai-builder` (`aplicar`) e validação (`validar`) |
| `experimentos` (feature `construcao`) | `Experimentos`: execuções longas em segundo plano (neuroevolução, ES, teste de fase, eras) com progresso, cancelamento e resultados em `<projeto>/.evengia/experimentos/<id>/` |

O `build.rs` gera o código de `proto/onnx/onnx.proto` com o `protoc` do
`protoc-bin-vendored`: nada precisa estar instalado.

### 1.2 Features

| Feature | Padrão | O que liga |
| --- | --- | --- |
| `gpu` | sim | `agents::gpu` (wgpu + pollster); sem ela, tudo roda na CPU |
| `llm` | sim | `agents::llm` (traz o crate `motor`) |
| `construcao` | sim | `agents::playtest`, `agents::builder` e `agents::experimentos` (e `llm`); traz as dependências `api`, `game`, `nav` e `png` |

O exemplo `gpu_lote` exige `gpu`; `motor_llm` e `motor_llm_simulado` exigem `llm`. Para compilar
sem GPU:

```powershell
cargo run -p agents --release --no-default-features --features llm --example neuroevolucao
```

### 1.3 Dependências

O `agents` depende de `sim-core`, `bodies`, `world`, `materials` e `sim-lod` (ver
`crates/agents/Cargo.toml`); com `llm`, também de `motor`. Sem a feature `construcao`, não usa o `api` nem o `game`: os
ambientes usam `World<()>` e o pool de mundos é o próprio (`pool::WorldPool`), no lugar do
`api::HeadlessPool`. Com `construcao`, o `playtest` usa a engine da `api`, o `game` e o `nav`.

---

## 2. Interface de agente

### 2.1 `AgentEnv`

Trait em `crates/agents/src/env.rs`. Observações e ações são vetores `f32` de tamanho fixo,
descritos por `ObservationSpec` e `ActionSpec` (nomes, mínimo e máximo de cada componente; a
ação tem `kind`: `Continuous` ou `MuscleActivation`).

| Método | Papel |
| --- | --- |
| `name()` | Nome registrado (`pendulo`, `criatura`...) |
| `observation_spec()`, `action_spec()` | Especificações |
| `reset_into(seed, obs)` | Começa um episódio de forma determinística a partir do seed |
| `step_into(acao, obs) -> StepOutcome` | Avança um passo fixo: `reward`, `terminated` (fim natural), `truncated` (limite de tempo) |
| `info()` | Informações extras (`BTreeMap<String, f64>`, ordem estável) |
| `reset(seed)`, `step(acao)` | Versões no estilo Gym, prontas sobre as anteriores |
| `save_state()`, `load_state(bytes)` | Snapshot do estado completo (opcional; padrão `Unsupported`) |

As políticas produzem ações normalizadas em `[-1, 1]`; `ActionSpec::from_unit` leva à faixa do
ambiente. `run_episode(env, politica, seed, max_passos, buffers)` roda um episódio sem alocar e
devolve `EpisodeSummary { total_reward, steps, terminated }`.

### 2.2 Ambientes nativos e o registro

`agents::envs::make(nome, &params)` cria um ambiente pelo nome; `params` é um
`BTreeMap<String, f64>` (os `kwargs` do Python). Parâmetro desconhecido ou fora da faixa é erro
com a lista dos aceitos. Outros ambientes entram com `envs::register(nome, fábrica)`.

| Nome | Ambiente | Observação | Ação | Parâmetros |
| --- | --- | --- | --- | --- |
| `pendulo` | Pêndulo invertido sobre o `sim-core` (2D, pivô + massa + restrição de distância XPBD). Mesma tarefa do `Pendulum-v1`; trunca em `passos_max` | `[cos θ, sen θ, θ̇]` | `[torque]` em ±`torque_max` N·m | `comprimento` (1,0), `massa` (1,0), `gravidade` (9,81), `dt` (0,05), `subpassos` (8), `torque_max` (4,0), `vel_max` (8,0), `passos_max` (200), `angulo_inicial` (π), `vel_inicial` (1,0) |
| `carrinho` | CartPole clássico com força contínua (Euler explícito) | `[x, ẋ, θ, θ̇]` | `[força]` em `[-1, 1]` × `forca_max` | `gravidade` (9,8), `massa_carrinho` (1,0), `massa_haste` (0,1), `meio_comprimento` (0,5), `forca_max` (10,0), `dt` (0,02), `x_limite` (2,4), `theta_limite` (12° em rad), `passos_max` (500), `ruido_inicial` (0,05) |
| `criatura` | Criatura de quatro patas na cena `cenas/criatura_lama.scene.ron` (chuva e lama), `World` completo | sensores do corpo + relógio do CPG (+ visão/audição opcionais) | modulação do CPG ou excitação por músculo | `segundos` (15), `carne` (espaçamento da carne; 0 = o da cena), `modo` (0 = CPG, 1 = músculos), `ajuda` (0), `visao` (1 liga, 32×24), `audicao` (1 liga), `fase_aleatoria` (0/1) |
| `humano` | Humano do MPFB com músculos do OpenSim, cena `cenas/humano_anda.scene.ron` (chão plano, anda para +X) | idem | idem (CPG de 2 pernas) | os mesmos de `criatura`; padrão `segundos` 10, `ajuda` 1,0 |

Ambientes de corpo (`CorpoEnv`, `crates/agents/src/envs/corpo_env.rs`):

- Recompensa por passo: `peso_avanco × avanço do centro de massa na frente do corpo −
  peso_energia × média(excitação²) × dt − peso_lateral × |desvio lateral|` (+ `bonus_vivo` no
  humano). Queda (tronco tombado ou centro de massa baixo demais) termina o episódio com
  `− penalidade_queda`.
- O mundo é montado uma vez, aquecido com o controlador de equilíbrio e fotografado; cada
  `reset` restaura esse snapshot. O `seed` só muda a fase inicial do CPG quando
  `fase_aleatoria` está ligada.
- Perfis: a cena como está ("perfil completo") ou com a carne mais espaçada
  (`espacamento_carne`/`carne`, o "perfil de treino", mais leve).
- `info()` traz `distancia`, `lateral`, `energia`, `avanco_passo`, `caiu`, `passo` e `tempo`.
- Projeto usado: `%TEMP%\evengia-agents\projeto` (`envs::projeto_padrao()`), criado do modelo
  embutido da engine por `envs::preparar_projeto`, que também grava a cena do humano e as
  amostras `assets/amostras/humano_corpo.osim` e `assets/amostras/humano.mhm` (copiadas de
  `assets/samples/` do repositório).

### 2.3 Lote: `VecEnv`

`VecEnv` (`crates/agents/src/vec_env.rs`) avança N instâncias em paralelo com buffers planos
(instância `i` na linha `i`): observações `N × obs_dim`, ações `N × act_dim`, recompensas,
`terminou` e `truncado` (`u8`), e observações finais (como o `final_observation` do Gymnasium).

- `VecEnv::make(nome, n, &params, seed)`, `from_factory`, `new`.
- Reinício automático (ligado por padrão, `set_auto_reset`): a instância que termina recomeça no
  mesmo passo com o próximo seed da sua sequência.
- Seeds: a instância `i` usa `DetRng::new(seed).fork(i)`; o resultado não depende da quantidade
  de fios.

### 2.4 Memória compartilhada `EVAG`

`SharedBuffers` (`crates/agents/src/shm.rs`) põe os buffers do `VecEnv` num arquivo mapeado para
outro processo (Python, C#, o ModBridge) ler observações e escrever ações sem cópia por gRPC.

Cabeçalho de 128 bytes, little-endian:

| Deslocamento | Tipo | Campo |
| --- | --- | --- |
| 0 | `[u8; 4]` | assinatura `EVAG` |
| 4 | `u32` | versão do layout (1) |
| 8 | `u64` | contador de escrita da engine (seqlock: ímpar = escrevendo) |
| 16 | `u64` | passo do lote publicado |
| 24 | `u32` | N (instâncias) |
| 28 | `u32` | `obs_dim` |
| 32 | `u32` | `act_dim` |
| 36 | `u32` | reservado |
| 40 | `u64` | contador de ações do cliente |
| 48..88 | `u64` × 6 | deslocamentos de observações, ações, recompensas, `terminou`, `truncado` e tamanho total |
| 96..128 | — | reservado (zeros) |

Seções alinhadas a 64 bytes. Protocolo: o cliente escreve as ações e incrementa o contador de
ações; a engine lê (`read_actions`), avança e publica (`publish`): contador ímpar, cópia, passo,
contador par. Quem vir o mesmo valor par antes e depois de copiar tem um retrato consistente.

---

## 3. Políticas e aprendizado

### 3.1 `Mlp`

`agents::Mlp` (`crates/agents/src/policy.rs`): camadas densas com ativação `Linear`, `Tanh`,
`Relu` ou `Sigmoid`. Os parâmetros ficam num vetor plano: por camada, `W` em ordem de linhas
(`saídas × entradas`) seguido do viés — o mesmo layout do `Gemm` do ONNX com `transB = 1` e do
`nn.Linear` do PyTorch.

- Criação: `Mlp::with_hidden(entradas, &[ocultas...], saídas, ativ_oculta, ativ_saida, &mut rng)`,
  `Mlp::random`, `Mlp::zeros`, `Mlp::from_params`.
- Inferência: `forward`, `forward_vec`, `forward_batch`, `forward_batch_par`. A ordem das contas é
  fixa, então passo único, lote sequencial e lote paralelo dão o mesmo resultado bit a bit.

### 3.2 Neuroevolução (`Population`)

`agents::Population` (`crates/agents/src/neuro.rs`). Cada geração (`evolve(fitness)`): avalia todos
em paralelo com `fitness(&Mlp, seed) -> f32`, recolhe na ordem dos indivíduos, guarda o campeão,
aplica especiação opcional, copia a elite e completa com filhos (torneio ou truncamento,
cruzamento uniforme opcional, mutação gaussiana).

| `PopulationConfig` | Padrão | Significado |
| --- | --- | --- |
| `size` | 64 | Indivíduos por geração |
| `elitism` | 2 | Melhores copiados sem mudança |
| `selection` | `Truncation { fraction: 0.2 }` | Seleção dos pais |
| `mutation` | `sigma` 0,1, `rate` 1,0, `adaptive` false | Mutação (autoadaptativa opcional: `tau`, limites de `sigma` e `taxa`) |
| `crossover_rate` | 0 | Chance de cruzamento uniforme |
| `speciation` | `None` | Especiação por distância dos parâmetros |
| `shared_seed` | true | Todos da geração avaliados com o mesmo seed |

Checkpoints: `save_checkpoint`/`load_checkpoint` (JSON, `to_json`/`from_json`); `state_hash()`
compara populações.

### 3.3 Estratégia de evolução (`EvolutionStrategy`) e `refine`

OpenAI-ES com amostragem antitética: a cada `step`, `pairs` direções avaliadas em `θ ± σε` (em
paralelo, recolhidas em ordem fixa), notas por posição centradas e Adam (ou SGD com momento).
`EsConfig` padrão: `pairs` 32, `sigma` 0,05, `learning_rate` 0,02, `rank_shaping` e
`eval_center` ligados, `shared_seed` ligado. `es::refine` é o "aprendizado durante a vida" das
eras: ajusta a política herdada; a diferença pode virar cultura.

### 3.4 Pools para treino headless

- `EnvPool` (`crates/agents/src/pool.rs`): N ambientes atrás de `Mutex`; `episode_return(&mlp,
  seed)` e `evaluate(&[mlp], seed)` servem direto de função de aptidão para `Population::evolve` e
  `EvolutionStrategy::step`. Cada instância roda no seu próprio pool rayon de um fio, então a
  vazão cresce com o número de mundos até encher os núcleos.
- `WorldPool`: N mundos reabertos do mesmo snapshot base; cada tarefa começa restaurando o
  snapshot (`World::restore`), resultados na ordem das tarefas.
- `CorpoEnv::pool(config, n)` monta o pool de ambientes de corpo.

### 3.5 Agente de corpo (`CorpoAgente`)

`crates/agents/src/corpo.rs`. O mesmo código monta a observação e aplica a ação no treino
(`Criatura`, `Humano`) e no jogo (`PolicyExtension`), então a política se comporta igual nos dois.

Observação (`CorpoAgente::observe`): sensores do corpo (`bodies::BodySensors`: ângulos,
velocidades, comprimentos, tensões e ativações dos músculos, orientação do tronco e da cabeça,
velocidade e altura do centro de massa, contato de cada osso, temperatura, dano e dor), o
relógio do CPG (`sen`, `cos` da fase) e, opcionalmente, visão (profundidade e temperatura por
pixel) e audição (os sons mais fortes no referencial da cabeça, 4 valores cada).

Ação (`ModoAcao`), sempre em `[-1, 1]` na saída da política:

| Modo | Nome curto | O que a política controla |
| --- | --- | --- |
| `ModoAcao::Cpg` (padrão) | `cpg` | Um gerador central de padrões: frequência global e, por perna, amplitude e viés do quadril, amplitude e viés do joelho e desvio de fase. Os alvos viram excitações por ponto de equilíbrio. |
| `ModoAcao::Musculos` | `musculos` | Excitação de cada músculo, `(a + 1) / 2` |

| `CorpoConfig` | Padrão | Significado |
| --- | --- | --- |
| `modo` | `Cpg` | Modo da ação |
| `cpg` | `CpgConfig` (frequência 1,5 Hz, `amp_quadril` 0,6, `vies_quadril` 0,3, `amp_joelho` 0,8, `vies_joelho` 0,3, `desvio_fase` 0,25, `pretensao` 0,01, `padrao` `Auto`) | Faixas do CPG |
| `visao` | `None` | `world::VisionConfig` (padrão 32×24, 90°, 30 m) |
| `audicao` | `None` | `world::HearingConfig` |
| `sons` | 4 | Sons na observação |
| `ajuda` | 0 | Ajuda externa que mantém o tronco na orientação do spawn |
| `frente` | `None` (+Z) | Frente do corpo; modelos do OpenSim olham para +X |

As excitações vão para o mundo por `world::InputEvent::Musculos` (o controle do corpo passa a
externo), então um replay gravado com `world::ReplayRecorder` reproduz a política.

### 3.6 Genoma, cultura e eras

- `Genome` (`genome.rs`): genes do corpo (`BodyGenes`: espécie, altura, força muscular, gordura,
  metabolismo, proporções) que viram `BodyParams`, pesos iniciais da política e parâmetros de
  mutação autoadaptativos. `mutate`, `crossover`, `express`, `distance`.
- `CulturalMemory` (`culture.rs`): o que um indivíduo aprende na vida (`PolicyDelta` = aprendida −
  herdada) fica fora do genoma e pode ser imitado; prestígio por ganho, cópias e recência, com
  decaimento a cada era.
- `era_step` (`eras.rs`) sobre a trait `PopulationHost` (vivos, genoma, aptidão, capacidade,
  nascer, morrer): os piores morrem, os pais são escolhidos por aptidão, os filhos nascem de
  cruzamento e mutação e, com alguma chance, imitam um traço cultural.
- `PopulacaoGenetica` (`eras_mundo.rs`): genomas de uma espécie do agregado (ex.: `lagarto`). A
  cada era, o mundo avança `anos` pelo caminho das eras (`World::fast_forward_years`), a aptidão
  vem do ambiente do agregado (clima, comida, locomoção medida) e `era_step` faz a seleção.
  Limite atual: os genes não voltam para os parâmetros da espécie no agregado.

---

## 4. ONNX

`crates/agents/src/onnx.rs`.

- `onnx::export(&mlp)`, `export_with(&mlp, &ExportOptions)`, `save(&mlp, caminho)`: um `Gemm`
  (+ `Relu`/`Tanh`/`Sigmoid`) por camada, opset 13, IR 7, entrada `obs` `[lote, entradas]` (lote
  dinâmico, `dim_param = "lote"`), saída `acao` `[lote, saídas]`, pesos em `raw_data`
  little-endian com `transB = 1` — o mesmo que o `torch.onnx.export` gera para `nn.Linear`.
  Produtor `evengia-agents`; `ExportOptions::metadata` grava metadados extras.
- `onnx::import(bytes)`, `load(caminho)`, `import_with_metadata(bytes)`: lê MLPs em cadeia com
  `Gemm`, `MatMul` + `Add`, `Relu`, `Tanh`, `Sigmoid`, `Identity`, `Dropout` (inferência),
  `Flatten` (eixo 1), `Constant` e `Transpose` de constantes, pesos em `raw_data`, `float_data`
  ou `double_data`, com inicializadores listados ou não como entradas do grafo (como o exportador
  antigo do PyTorch faz).
- Políticas de corpo: `politicas::save_policy(caminho, &mlp, &corpo_config)` grava a
  `CorpoConfig` como JSON no metadado `evengia.corpo`; `politicas::load_policy(caminho)` lê a rede
  e a configuração (padrão se o metadado faltar).

Uma rede treinada fora (PyTorch, por exemplo) pode entrar na engine se for um MLP nesse formato e
tiver as dimensões de observação e ação do corpo.

---

## 5. Exemplos executáveis do `agents`

Todos em `crates/agents/examples/`. Os de corpo (criatura, humano, eras) são pesados: rode com
`--release`.

**Pasta de saída.** Os exemplos gravam na pasta de build do cargo, três níveis acima do
executável (`<target>/<perfil>/examples/` → `<target>`). Com o `target` padrão do workspace, a
política da criatura vai para `target\politicas\criatura.onnx`. Os cabeçalhos dos exemplos citam
`target/a-ai/...` porque foram escritos com `CARGO_TARGET_DIR=target\a-ai`; com essa variável, os
caminhos ficam exatamente como nos cabeçalhos. Use o mesmo `CARGO_TARGET_DIR` no treino e nos
exemplos que leem a política (`politica_no_jogo`, `eras_evolucao`).

| Exemplo | Comando | O que mostra | Saídas |
| --- | --- | --- | --- |
| `neuroevolucao` | `cargo run -p agents --release --example neuroevolucao -- [gerações=80]` | Neuroevolução no pêndulo: curva por geração, mesma semente → mesmo resultado, checkpoint retomado chega ao mesmo fim, campeão em ONNX | `<target>\neuro_checkpoint.json`, `<target>\pendulo_elite.onnx` |
| `es_refino` | `cargo run -p agents --release --example es_refino -- [iterações=60]` | OpenAI-ES no pêndulo; aprendizado individual vira traço cultural; um irmão melhora só por imitação | — |
| `vec_env` | `cargo run -p agents --release --example vec_env` | 256 pêndulos e 256 carrinhos em paralelo com reinício automático; buffers publicados num arquivo `EVAG` e lidos de volta; snapshot e restauração | `<target>\vec_env.evag` |
| `onnx_roundtrip` | `cargo run -p agents --example onnx_roundtrip` | Exporta, reimporta e compara; lê um grafo no formato do `torch.onnx.export`; recusa arquivos inválidos | `<target>\politica.onnx`, `<target>\estilo_torch.onnx` |
| `gpu_lote` (feature `gpu`) | `cargo run -p agents --release --example gpu_lote` | 4096 agentes × MLP 32 → 64 → 64 → 8 na GPU e na CPU (sequencial e rayon), tempo por passo, erro máximo GPU × CPU, as quatro ativações e um lote de 65 536 | — |
| `genoma` | `cargo run -p agents --release --example genoma -- [eras=15]` | Mutação, cruzamento e expressão do genoma; eras num mundo de brinquedo (`PopulationHost`) com aprendizado e cultura | — |
| `sentidos_agente` | `cargo run -p agents --release --example sentidos_agente` | Visão (16 × 12 raios: profundidade e temperatura) e audição (4 sons mais fortes) na observação da criatura | — |
| `fase2_criatura` | `cargo run -p agents --release --example fase2_criatura -- [gerações=30] [cpg\|musculos] [segundos_treino=6] [segundos_avaliacao=18] [--retomar] [--so-avaliar]` | Treino da criatura na lama (ver §6) | `<target>\politicas\criatura.onnx`, `criatura_checkpoint_aberto.json`, `criatura_checkpoint_<modo>.json`, `criatura_melhor.evreplay` |
| `humano_anda` | `cargo run -p agents --release --example humano_anda -- [gerações=40] [segundos=10] [--retomar]` | Humano do MPFB com músculos do OpenSim andando por controlador treinado (ver §7) | `<target>\politicas\humano.onnx`, `humano_checkpoint.json` |
| `politica_no_jogo` | `cargo run -p agents --release --example politica_no_jogo -- [segundos=6]` | A política da criatura rodando dentro da engine em 8 criaturas, determinismo e GPU × CPU (ver §8) | copia a política para `%TEMP%\evengia-agents\projeto\politicas\criatura.onnx` |
| `eras_evolucao` | `cargo run -p agents --release --example eras_evolucao -- [décadas=10] [amostra=2]` | Eras com genoma: uma espécie (`lagarto`) do mundo agregado evoluindo; indivíduos sobem ao nível ativo, andam, refinam a política e o ganho vira cultura | `<target>\eras\era_NNN.evsnap`, `<target>\eras\populacao_genetica.json` |
| `motor_llm` (feature `llm`) | `cargo run -p agents --example motor_llm` | Resolve o endereço, consulta a saúde e, com o motor aberto, faz uma pergunta curta e uma com JSON validado. Sem o motor, informa "motor-llm indisponível" e sai com sucesso | — |
| `motor_llm_simulado` (feature `llm`) | `cargo run -p agents --example motor_llm_simulado` | O cliente contra um motor simulado no mesmo processo (pipe próprio e TCP local): saúde, modelos, streaming, JSON validado com nova tentativa, cancelamento, prazo e motor caindo | — |

`eras_evolucao` usa a política da criatura (`<target>\politicas\criatura.onnx`) como política
inicial, se existir. `politica_no_jogo` sem essa política só avisa "rode antes o exemplo
fase2_criatura" e sai.

Os exemplos da feature `construcao` (`playtest_fase`, `playtest_impossivel`, `experimentos_demo`,
`builder_vila`, `builder_motor_simulado`) estão no §14.

---

## 6. Treinar a criatura (`fase2_criatura`)

> Resultados e tempos citados aqui e na §7 são da versão 1; com o solver novo, a medir (fase 11).

> **Alpha**: o treino de locomoção (a criatura aprendendo a andar na lama; o humano andando por
> controlador treinado) foi adiado e está em estágio alpha — as políticas atuais andam pouco e o
> humano ainda cai. Situação, números e como retomar: [IA-LOCOMOCAO.md](IA-LOCOMOCAO.md).

Entrega da Fase 2: "a criatura aprendendo a andar em terreno que vira lama com chuva".

```powershell
# padrão: 30 gerações, modo CPG, episódios de 6 s, avaliação de 18 s
cargo run -p agents --release --example fase2_criatura

# 60 gerações, excitação direta por músculo, episódios de 8 s, avaliação de 20 s
cargo run -p agents --release --example fase2_criatura -- 60 musculos 8 20

# continuar de onde parou (mesmo modo)
cargo run -p agents --release --example fase2_criatura -- 60 cpg --retomar

# só avaliar a política já gravada
cargo run -p agents --release --example fase2_criatura -- --so-avaliar
```

Os argumentos posicionais são lidos ignorando os que começam com `--`.

O que acontece:

1. **Pool.** Monta um mundo da cena `criatura_lama` por fio (rayon), no perfil de treino (carne a
   0,08 m), e mede a vazão (passos por segundo somados e quantas vezes o tempo real).
2. **Fase 1 (metade das gerações):** só a modulação em malha aberta — os vieses da saída da rede
   (no modo CPG, 21 valores); mutação `sigma` 0,25. Checkpoint em `criatura_checkpoint_aberto.json`.
3. **Fase 2:** a rede inteira (32 neurônios, realimentação dos sensores) a partir da melhor marcha
   da fase 1, mutação `sigma` 0,03. Checkpoint em `criatura_checkpoint_<modo>.json`; a melhor
   política é gravada em `criatura.onnx` a cada geração (com a `CorpoConfig` nos metadados).
   População = número de fios (mínimo 8), elite 2, truncamento de 25 %.
4. **Avaliação** por `segundos_avaliacao` com chuva e lama: a política na cena completa (carne
   fina da cena), o controlador de marcha feito à mão na cena completa e a política no perfil de
   treino, lado a lado; grava o replay da política na cena completa em
   `criatura_melhor.evreplay`.
5. **Determinismo:** o mesmo episódio duas vezes no mesmo mundo → "idênticos".

Saída típica (formato): `pool: N mundos …`, `vazão: …`, a tabela
`fase ger. | melhor (≈ m) | média | mediana | s/geração` (a recompensa é ≈ 10 × metros − energia −
queda), `política gravada em …\politicas\criatura.onnx`, as linhas de avaliação, `resumo: …` e
`determinismo (60 passos duas vezes, mesmo mundo): … → idênticos`.

---

## 7. Treinar o humano (`humano_anda`)

> **Alpha**: o treino de locomoção (a criatura aprendendo a andar na lama; o humano andando por
> controlador treinado) foi adiado e está em estágio alpha — as políticas atuais andam pouco e o
> humano ainda cai. Situação, números e como retomar: [IA-LOCOMOCAO.md](IA-LOCOMOCAO.md).

Critério de pronto da v1.0: "um humano importado do MPFB com músculos do OpenSim, andando por
controlador treinado".

```powershell
cargo run -p agents --release --example humano_anda              # 40 gerações, episódios de 10 s
cargo run -p agents --release --example humano_anda -- 80 12     # 80 gerações, 12 s
cargo run -p agents --release --example humano_anda -- 80 12 --retomar
```

- Corpo: `{"osim": "assets/amostras/humano_corpo.osim", "mhm": "assets/amostras/humano.mhm"}` —
  altura, massa e carne do humano do MPFB; esqueleto e 14 músculos de Thelen do OpenSim (pelve,
  pernas e tronco do gait2392 2D). Cena `cenas/humano_anda.scene.ron`, gravada no projeto do
  exemplo por `preparar_projeto`.
- Política de 32 neurônios modulando um CPG de duas pernas. Fase 1 (um terço das gerações): só a
  modulação em malha aberta, com ajuda 1,0. Fase 2: a rede inteira.
- Currículo: a ajuda externa (só na orientação da pelve, sem empurrar o centro de massa) começa
  em 1 e cai 0,2 cada vez que o melhor indivíduo anda a meta de 3 m sem cair. O modelo do OpenSim
  é sagital (sem abdução do quadril): sem nenhuma ajuda ele não se equilibra de lado, e o relatório
  diz quanto de ajuda restou.
- Saídas: `<target>\politicas\humano.onnx` (gravado com a `ajuda` final na `CorpoConfig`) e
  `humano_checkpoint.json` (população + nível de ajuda + histórico; `--retomar` continua dele).
- No fim, avalia a elite com a ajuda final e sem ajuda nenhuma (distância, velocidade, pisadas,
  se caiu, ms por passo).

---

## 8. Usar uma política treinada numa cena

Projetos prontos que fazem isso: `exemplos/criatura` (a política da criatura ao lado da marcha
feita à mão, na chuva que faz lama) e `exemplos/humano` (o humano do MPFB com músculos do
OpenSim). O verificador deles (`cargo run -p exemplos-verif --release --example
verificar_projetos -- criatura humano`) monta o mundo com a `PolicyExtension` e mede quanto cada
corpo andou.

### 8.1 Na cena (`*.scene.ron`)

O controlador de um `Corpo` com prefixo `ia:` (ou `IA:`) e um arquivo terminado em `.onnx`,
caminho relativo à pasta do projeto, põe o corpo sob a política:

```ron
(
    id: "criatura",
    nome: "Criatura",
    transform: (translation: (0.0, 0.05, -2.0)),
    tags: ["no_chao"],
    kind: Corpo(
        def: {"species": "Critter", "height": 0.5, "mass": 10.0, "proportions": {"legs": 4.0}, "especie": "lagarto", "seed": 3},
        controlador: Some("ia:politicas/criatura.onnx"),
    ),
),
```

Passos:

1. Treine (§6) e copie `<target>\politicas\criatura.onnx` para `<projeto>\politicas\criatura.onnx`.
2. Troque o `controlador` da entidade (no modelo de projeto, `cenas/criatura_lama.scene.ron` usa
   `Some("marcha:auto:1.0")`) por `Some("ia:politicas/criatura.onnx")`.
3. O mundo precisa ter a extensão `agents::politicas::PolicyExtension`.

O que a extensão faz (`crates/agents/src/politicas.rs`):

- Ao montar o mundo (`on_build`), procura as entidades `Corpo` com controlador `ia:<arquivo.onnx>`,
  carrega cada política com `load_policy` (rede + `CorpoConfig` do metadado `evengia.corpo`) e
  cria um `CorpoAgente` por corpo. Corpos com a mesma política e a mesma configuração formam um
  grupo e rodam em lote.
- A cada passo: lê os sensores de todos os corpos do grupo, roda a política em lote e escreve as
  excitações para o passo seguinte (o mesmo laço do treino); aplica a `ajuda` da configuração.
- A rede precisa servir para o corpo: entradas = tamanho da observação e saídas = tamanho da ação
  (que dependem do corpo, do modo e dos sentidos). Se não servir, ou se o arquivo não abrir, a
  extensão registra um aviso no log (`política '…' não serve para o corpo de '…'`) e não
  controla o corpo.
- No `world`, o texto `ia:...` faz o controlador do corpo ser `externo` (ativações vindas de
  fora); sem a extensão, nada as envia.
- Estado do CPG de cada corpo vai no snapshot do mundo (blob `"politicas"`) e no hash.

Também dá para pôr um corpo sob uma política por código:
`PolicyExtension::new().control("entidade", "nome", mlp, corpo_config)`;
`without_discovery()` desliga a busca por `ia:` na cena.

### 8.2 Montando o mundo com a extensão (Rust)

Como no exemplo `politica_no_jogo`:

```rust
use agents::politicas::{Inferencia, PolicyExtension};
use world::{Scene, World, WorldOptions};

let cena: Scene = Scene::load(&raiz.join("cenas/criatura_lama.scene.ron"))?;
let mut opts = WorldOptions::for_project(&raiz);
opts.cena_caminho = Some("cenas/criatura_lama.scene.ron".into());
opts.extensoes = vec![Box::new(PolicyExtension::new().with_inference(Inferencia::Auto, 256))];
let mut mundo = World::from_scene(cena, opts)?;
mundo.step_n(360);
```

Com a `api` em processo, a extensão entra por `api::EngineConfig::extensoes` (e
`fabrica_extensoes`, para reinstalá-la quando o mundo é refeito).

```powershell
cargo run -p agents --release --example fase2_criatura
cargo run -p agents --release --example politica_no_jogo -- 6
```

O `politica_no_jogo` copia a política para o projeto do exemplo, põe a criatura e mais sete
cópias (sem carne) sob `ia:politicas/criatura.onnx` e mostra: quanto cada uma andou, o
determinismo (duas execuções na CPU e uma restaurada de um snapshot no meio → hashes iguais) e a
diferença GPU × CPU.

Nos executáveis: o `api` não depende do `agents`, então cada executável compõe a extensão pela
fábrica de extensões do `api::EngineConfig`:
`cfg.with_extension_factory(agents::politicas::fabrica())` (entra no primeiro mundo e nos
refeitos). Fazem isso o `evengia-runtime`, o `evengia-editor` e o `evengia` (`rodar`,
`servidor` e o `evengia-mcp` em modo headless, por `mcp::EngineHeadless::com_extensoes`); o log
mostra `políticas ONNX: 'politicas/criatura.onnx' → criatura` (`agents::politicas::resumo`; no
editor também nas notas da abertura). Sem corpo de IA na cena, a extensão fica fora do hash do
mundo (replays antigos continuam valendo). A ferramenta MCP `fase_rodar_headless` abre o mundo
dela com a mesma fábrica (`EngineToolsProvider::com_extensoes`, no editor, no `evengia servidor`
e no `evengia-mcp`), então a fase testada pelo MCP anda pelas mesmas políticas.

---

## 9. Python: `agents-py` e o módulo `evengia_gym`

O crate `agents-py` (`crates/agents-py`) gera, com PyO3 (ABI estável, Python 3.9+), o módulo
`evengia_gym`: os mesmos ambientes do Rust com a API do Gymnasium.

### 9.1 Compilar e instalar (Windows)

```powershell
cargo build -p agents-py --release
New-Item -ItemType Directory -Force target\python
Copy-Item target\release\evengia_gym.dll target\python\evengia_gym.pyd
python crates\agents-py\python\exemplo_gym.py target\python
```

No Windows, o `evengia_gym.dll` gerado precisa ser copiado como `evengia_gym.pyd` numa pasta do
`sys.path` (comentário do `crates/agents-py/Cargo.toml`). O `exemplo_gym.py` procura o módulo na
pasta dada como primeiro argumento, senão na variável `EVENGIA_GYM_PASTA`, senão em
`target/a-ai/python` (relativo à raiz do repositório).

### 9.2 API

```python
import evengia_gym

print(evengia_gym.__version__, evengia_gym.ambientes())   # ['carrinho', 'criatura', 'humano', 'pendulo']

env = evengia_gym.Env("pendulo", seed=1)
obs, info = env.reset(seed=123)
obs, recompensa, terminou, truncado, info = env.step([0.5])

criatura = evengia_gym.Env("criatura", carne=0.08, segundos=4, modo=0)

lote = evengia_gym.VecEnv("pendulo", n=64, seed=7)
obs, infos = lote.reset()
obs, recompensas, terminou, truncado, infos = lote.step([[0.0]] * 64)
```

| Item | Assinatura | Retorno / observações |
| --- | --- | --- |
| `Env` | `Env(nome="pendulo", seed=0, **params)` | Uma instância. Parâmetros só numéricos (ver §2.2); desconhecido → `ValueError` |
| `Env.observation_space` | propriedade | `dict` com `shape`, `low`, `high`, `names`, `dtype` |
| `Env.action_space` | propriedade | o mesmo + `kind` (`continuous` ou `muscle_activation`) |
| `Env.reset` | `reset(seed=None, options=None)` | `(obs, info)`; `info["seed"]` traz o seed usado. Sem seed, usa o próximo de uma sequência SplitMix64 a partir do `seed` do construtor |
| `Env.step` | `step(acao)` | `(obs, recompensa, terminou, truncado, info)`. A ação pode ser lista, tupla, um número (ação de 1 componente) ou qualquer iterável (array numpy) |
| `Env.save_state` / `load_state` | `save_state()` → `bytes`; `load_state(bytes)` | Snapshot para repetir o episódio |
| `Env.close` | `close()` | Nada a liberar (compatibilidade) |
| `VecEnv` | `VecEnv(nome="pendulo", n=8, seed=0, **params)` | N instâncias em paralelo, sem o GIL, com reinício automático |
| `VecEnv.reset` | `reset(seed=None, options=None)` | `(obs[N], infos[N])`; com seed, recomeça a sequência |
| `VecEnv.step` | `step(acoes)` (lista de N listas) | `(obs, recompensas, terminou, truncado, infos)`; quando um episódio acaba, o `info` traz `final_observation` e `episodio` (`r`, `l`, `terminou`) |
| `VecEnv.step_flat` | `step_flat(acoes)` (lista plana `N × act_dim`) | `(obs planas, recompensas, terminou, truncado)`, mais rápido |
| `VecEnv.num_envs`, `len(lote)` | — | N |
| `ambientes()` | — | Nomes registrados |
| `gymnasium_env` | `gymnasium_env(nome="pendulo", seed=0, **params)` | Um `gymnasium.Env` de verdade (`spaces.Box`, arrays `float32`). Precisa de `gymnasium` e `numpy`; sem eles, `ImportError` com a explicação |

Nos ambientes `criatura` e `humano`, o `info` traz `distancia`, `lateral`, `energia`,
`avanco_passo`, `caiu`, `passo` e `tempo`. O exemplo `crates/agents-py/python/exemplo_gym.py`
mostra um episódio aleatório, uma política de energia + PD no pêndulo, o lote, o carrinho, erro de
parâmetro desconhecido, snapshot/restauração, os corpos com músculos e o `gymnasium_env`.

---

## 10. IA de linguagem e geração: o motor-llm

O [motor-llm](https://github.com/evmach-os/motor-llm) é um programa externo e opcional. A Evengia é só
cliente: nenhum outro caminho fala com modelos.

| Item | Valor |
| --- | --- |
| Cliente | crate `motor` (`motor::Motor`) |
| Contrato | `proto/motorllm/v1/motorllm.proto`, protocolo 8. Motor mais antigo: o recurso que falta devolve `ErroMotor::RecursoAusente`, com a versão necessária |
| Endereço | o explícito → `MOTORLLM_ENDERECO` (`pipe://nome` ou `tcp://host:porta`) → pipe `\\.\pipe\motor-llm`, se existir → `127.0.0.1:47950` (prazo de 500 ms) |

- **Conexão só nesta máquina**: host de fora é recusado. Mas o **modelo pode ser online**: o motor
  repassa a um provedor se o usuário tiver aceitado. Cada resposta diz modelo, provedor, onde rodou e custo
  (ou "não informado").
- **Opcional**: sem o motor, as chamadas falham rápido (`MotorIndisponivel`) e o resto da engine segue.

### 10.1 Funções e modelos

`Motor` cobre sete funções: conversa, imagem, modelo 3D, voz, transcrição, música e efeitos. O modelo é
escolhido por função, no chat do editor, e fica em `<projeto>/.evengia/ia-modelos.json`. **Usar o
padrão** não envia modelo: vale o que está definido no motor. A tela mostra quem respondeu, se é
online e o custo.

Todo pedido tem progresso e cancelamento (`motor::Contexto`), que também para a tarefa no motor. O 3D local
parte de imagem; o efeito sonoro local entende inglês e chinês. Tempos de geração: a medir (fase 11).

### 10.2 Quem autoriza

Toda conversa e geração passa por um `motor::Fiscal`. **Sem fiscal, o `Motor` recusa** o que não roda
comprovadamente neste computador, inclusive quando "usar o padrão" cairia num modelo online. O do projeto
(`estudio::fiscal_do_projeto`) usa o livro de gastos `mcp::Consentimento`, o mesmo para o chat, o MCP e a
construção assistida. As regras para o usuário (teto, reservas, licenças, uso online, modo autônomo)
estão no [GUIA.md §25](GUIA.md#25-gasto-modo-autônomo-e-licenças). Só um clique de pessoa na
interface aceita licença, baixa modelo ou libera uso online.

### 10.3 O agente que cria jogos (`estudio`)

`estudio::Estudio` conduz a conversa do chat ([GUIA.md §23](GUIA.md#23-criar-um-jogo)) com as ferramentas do
MCP em processo (`mcp::Catalogo`). Com contexto curto, só as do dia a dia vão ao modelo; as outras ele
acha com `ferramentas_buscar` e chama com `ferramenta_chamar`.

- **Limites** (`estudio::Config`): para depois de 4 voltas repetidas, 20 sem mudar o projeto, 3 verificações
  sem melhora ou 400 voltas num pedido. Compacta a conversa a 70% do contexto.
- **Pronto é medido** (`verificar_pronto`): scripts compilam, arquivos validam, o roteiro de vitória vence e
  o de derrota perde, sem erro, com 99% dos quadros em até 16,7 ms em 1920×1080 sem sincronia vertical.
  Dos roteiros (`testes/vitoria.roteiro.json`, `testes/derrota.roteiro.json`) só valem as entradas; vitória e
  derrota são as das regras do jogo.
- **Registro** em `<projeto>/.evengia/estudio/<id>/`: estado, conversa, tudo o que aconteceu e imagens. Uma
  sessão interrompida pode ser retomada, e cada pedido pode ser desfeito inteiro.
- O que vem de arquivos, assets, logs e web entra na conversa marcado como dado, não como instrução.

### 10.4 Perguntas avulsas (`motor::llm`)

`MotorLlm` (assíncrono) e `MotorLlmBloqueante` (síncrono, runtime próprio), para texto curto e JSON:

| Método | O que faz |
| --- | --- |
| `disponivel()` | `true` se o motor responde (resultado reaproveitado por 5 s) |
| `saude()`, `modelos()` | Estado do motor e modelos conhecidos |
| `perguntar(...)`, `perguntar_com(..., cancelar)` | Texto, ou resposta completa com origem e cancelamento |
| `perguntar_json::<T>(...)` | JSON pelo esquema, validado; se não validar, pergunta de novo mostrando o erro |

As ferramentas internas do motor, inclusive a busca na web, ficam sempre desligadas aqui.

```powershell
cargo run -p agents --example motor_llm
cargo run -p agents --example motor_llm_simulado   # sem precisar do motor de verdade
```

---

## 11. Determinismo

Regras gerais do projeto (`docs/CONTRACTS.md` §2) aplicadas à IA:

- Todo sorteio sai de `sim_core::DetRng`; nada usa o relógio do sistema no treino (só para medir e
  relatar). No Python, `reset()` sem seed usa uma sequência SplitMix64 fixa, nunca o relógio nem o
  `random` do Python.
- Avaliações em paralelo (rayon) são recolhidas em ordem fixa: a mesma semente da população dá o
  mesmo resultado com qualquer quantidade de fios; um checkpoint retomado chega ao mesmo fim
  (conferido pelo exemplo `neuroevolucao`).
- `Mlp`: ordem das somas fixa; passo único, lote sequencial e lote paralelo são iguais bit a bit.
- `VecEnv`: seeds por instância (`DetRng::new(seed).fork(i)`), independentes do número de fios.
- Ambientes de corpo: todo episódio parte do mesmo snapshot base; mesma política, mesmo retorno.
- Políticas no jogo: na CPU, mesmo mundo e mesmas políticas dão o mesmo resultado bit a bit; a
  GPU repete o mesmo shader na mesma ordem (determinística na mesma máquina), mas arredonda
  diferente da CPU (~1e-7 por passo), então o hash com GPU difere do hash com CPU. Para replays e
  comparações entre máquinas, use `Inferencia::Cpu`.
- As excitações entram no mundo como `InputEvent::Musculos`, então o replay reproduz a política.

Atenção nos exemplos de treino: `fase2_criatura` e `humano_anda` usam um mundo por fio e uma
população do tamanho do número de fios (mínimo 8). Em máquinas com outro número de núcleos o
treino é outro; para repetir exatamente, fixe o número de fios do rayon (variável
`RAYON_NUM_THREADS`).

---

## 12. GPU

- `agents::gpu::BatchInference` (feature `gpu`): uma passada por camada, multiplicação matriz ×
  lote em blocos de 16 × 16 com memória de grupo; pesos de todas as camadas num único buffer, no
  layout plano do `Mlp`. A soma segue a ordem da CPU; a diferença vem só de arredondamentos do
  hardware (FMA, `tanh`/`exp`).
- Device próprio (`BatchInference::new`, adaptador de alto desempenho) ou compartilhado com o
  render (`BatchInference::with_device`).
- `BatchPolicy::new` tenta a GPU e cai para a CPU (rayon) se não houver ou se der erro, registrando
  o motivo no log ("inferência em lote na CPU: …"); `BatchPolicy::cpu` força a CPU;
  `backend()` diz onde roda.
- Na `PolicyExtension`: `Inferencia::Cpu`, `Inferencia::Gpu` (com recuo para a CPU) ou
  `Inferencia::Auto` (padrão): GPU a partir de `limiar` corpos com a mesma política (padrão 256),
  CPU abaixo. Ajuste com `PolicyExtension::new().with_inference(Inferencia::Auto, limiar)`.
- Medição: `cargo run -p agents --release --example gpu_lote`.

---

## 13. Adaptador nativo do ModBridge

`docs/CONTRACTS.md` §8 e `crates/api/src/modbridge/`: a engine serve o **Control API** do
ModBridge (`proto/modbridge/v1/control.proto` e `common.proto`, cópias exatas do repositório
`modbridge`, protocolo 1.9) dentro do próprio processo — sem shim e sem Game Link — em
`127.0.0.1:47910` (só loopback). O host C# do ModBridge conecta com
`MODBRIDGE_CONTROL=tcp://127.0.0.1:47910`, e os cérebros, scripts e exemplos dele rodam sobre a
engine, tratando a Evengia como mais um jogo.

| Item | Valor (código) |
| --- | --- |
| Endereço | `127.0.0.1:47910` (`PORTA_PADRAO_MODBRIDGE`); variável `EVENGIA_MODBRIDGE` (`ENV_MODBRIDGE`) |
| Configuração | `api::ModBridgeConfig` (`from_env()`, `with_port(porta)`, `requested(opção, configuracoes)`, `evengia_api`: endereço da API gRPC anunciado nas capacidades `sim.*`); chave `modbridge` das `configuracoes` do projeto (`api::modbridge::CHAVE_PROJETO`) |
| Servidor | `api::ModBridgeServer::start(handle, cfg)` (thread própria com runtime tokio; soltar = parar) |
| Sessão | Uma só: `evengia-1`, jogo `evengia` |
| Papéis | Jogador = entidade com etiqueta `jogador`/`player`; companheiro = `companion`/`companheiro`; NPC = `npc` (ou corpo com controlador de IA) |
| Convenções | Metros, graus, milissegundos, ids em texto; Y para cima; yaw 0 = +Z, horário visto de cima |
| Movimento e navegação | Extensão `nav` (`api::navegacao`); fala = evento `dialog.line`; animação = `anim.play`; percepção pelos sentidos do `world` |

Capacidades declaradas (`api::modbridge::capabilities`; as que dependem do jogo só entram se ele as
tiver): `player.*` (query, movement, look, jump, teleport, use_item, attack, chat, inventory, equip,
autopilot, tasks), `world.*` (query, time, weather, block, spawn, despawn, objects),
`entity.parameters`, `npc.*` (query, move_to, follow, attack, look_at, animation, say, goals),
`companion.*` (spawn, control, inventory, dig, craft...), `perception.*` (vision, hearing), `events.*`
(entity, perception, companion), entrada virtual (`Input.*`), captura contínua de tela (`media.screen`) e
as extras da Evengia:

| Capacidade | Parâmetros anunciados |
| --- | --- |
| `sim.batch_agents` | `evengia_api`, `memoria_compartilhada` (caminho do arquivo da engine), `pool` = `api::HeadlessPool` (N mundos em paralelo, reinício por snapshot) |
| `sim.snapshot` | `evengia_api`, `pasta` dos snapshots, comando de chat `/snapshot salvar <nome>` / `/snapshot carregar <nome>` |
| `sim.fast_forward` | `evengia_api`, comando de chat `/eras <anos>` |
| `sim.genome` | `evengia_api`, `formato`: def do corpo (`species`, `height`, `mass`, `proportions`, `seed`) em `SpawnEntity` `extra.def` com tipo `corpo:<espécie>` |

O `player.chat` aceita os comandos `/tp x y z`, `/hora <0-24>`, `/tempo <clear|rain|thunder>`,
`/snapshot <salvar|carregar> <nome>` e `/eras <anos>`.

As primitivas (`player.autopilot`, `player.tasks` e as ações do companheiro) só executam; quem decide aonde
ir e o que quebrar é o host. Um "bloco" é uma célula de 1 m com partículas sólidas. `Input.*` vira ações
do protagonista pelo mapa de controles: não alcança menus nem texto. Não suportado (capacidade não
declarada → `UNIMPLEMENTED`): `world.blocks`, `companion.abilities`, `companion.appearance`,
`companion.voice`, `media.audio`, clipes, replay de vídeo, print em JPEG e o serviço `Listening`;
`mine`, `explore`, `obtain`, `staircase` e `scan` foram aposentados no protocolo 1.8. `Media.CaptureScreenshot` usa o capturador de tela da engine quando houver. Tudo que
muda o mundo passa pela `api::Engine` (entradas gravadas no replay).

Na própria Evengia, as peças de IA que essas capacidades expõem são `api::HeadlessPool` e o
`VecEnv`/memória `EVAG` do `agents` (lote), `World::snapshot`/`restore` (snapshot),
`World::fast_forward_years` e o RPC `Simulation.FastForward` (eras) e o `agents::Genome`
(genoma).

Para subir o adaptador com uma cena de demonstração (jogador, dois NPCs, muro, pedra que cai):

```powershell
cargo run -p api --example modbridge_ponte -- [--segundos 120] [--porta 47910] [--autoteste]
pwsh crates/api/tools/modbridge_demo.ps1   # sobe o exemplo e roda o host do ModBridge contra ele
```

`--autoteste` roda um cliente Rust do Control API (sessão, jogador, NPC contornando o muro,
companheiro seguindo, percepção, eventos, fala). Observação: o Control API do próprio ModBridge
usa `\\.\pipe\modbridge-control` e TCP `127.0.0.1:47900` (`proto/modbridge/v1/control.proto`); o
adaptador da Evengia usa a porta 47910.

Nos executáveis (`evengia-runtime`, `evengia-editor`, `evengia servidor`) o adaptador sobe por
`api::modbridge::start_requested` quando pedido de um destes jeitos:

| Pedido | Endereço |
| --- | --- |
| opção `--modbridge [endereço]` | o da opção; sem endereço, o de `EVENGIA_MODBRIDGE` ou `127.0.0.1:47910` |
| variável `EVENGIA_MODBRIDGE` definida | o da variável (`tcp://127.0.0.1:porta`; só loopback) |
| `configuracoes: {"modbridge": true}` no `projeto.evengia.ron` | `127.0.0.1:47910` (ou o da variável) |
| `configuracoes: {"modbridge": "tcp://127.0.0.1:47920"}` | o do projeto, se a opção e a variável não derem outro |

O endereço sai no log (no editor, nas notas da abertura; no `evengia servidor`, com a linha
`MODBRIDGE_CONTROL=...` para o host C#). Se o adaptador não sobe (porta ocupada, endereço fora
do loopback, `configuracoes.modbridge` que não é booleano nem texto), o executável mostra a
mensagem e segue sem ele.

> **Alpha**: não executado contra o host nesta versão do protocolo.

---

## 14. Teste automático de fases e construção assistida por IA

### 14.1 Teste automático de fases (`agents::playtest`)

Feature `construcao` (`crates/agents/src/playtest/`). Agentes jogam uma fase em modo headless,
muitas vezes em paralelo, e geram um relatório: se a fase pode ser vencida, onde os agentes
travam, quanto tempo levam, onde morrem ou ficam parados e quais caminhos usam.

- **Agente jogador por objetivos** (`Estrategia`): lê objetivos, condições, interações, gatilhos
  e diálogos do `game`, escolhe metas, navega pelo `nav` (`nav::AgentProfile`) e joga com as
  ações nomeadas `andar`, `pular` e `interagir`, as mesmas do jogador humano. Estratégias:
  `curioso`, `direto`, `cauteloso`, `aleatorio` (as quatro do padrão, em rodízio), `passivo` e
  `imprudente` (vai de propósito aos volumes perigosos para provar que as derrotas acontecem).
- **Execução paralela headless**: pool rayon próprio, mundos clonados do estado inicial comum
  (ou montados da cena com a semente de cada partida, com `variar_seed_mundo`); resultados em
  ordem fixa. Cada partida grava o seu replay `.evreplay` (em disco, por padrão só as
  problemáticas: `SalvarReplays::{Nenhum, Problematicas, Todas}`), que reproduz com o mesmo hash
  (`verificar_replay`).
- **Relatório** (`RelatorioPlaytest`): % de vitórias e derrotas, tempo até vencer (média,
  mediana, p90), causas de derrota, objetivos alcançados, onde trava, mapas de calor de mortes,
  de paradas e de caminhos (PNG com o chão navegável ao fundo), rotas mais usadas e as partidas
  problemáticas com o replay. Grava `relatorio.json`, `relatorio.txt`, `calor_mortes.png`,
  `calor_paradas.png` e `caminhos.png`.
- **Análise estática combinada** (`AnaliseEstatica`): a análise lógica do `game`
  (`analyze_world`) mais a navegação — cada região, entidade e alvo de que um objetivo precisa é
  conferido no campo de navegação a partir do início do jogador.
- Pasta de saída padrão: `<projeto>/.evengia/playtest/<cena>-<semente>` (`PASTA_PLAYTEST`).
- Determinismo: a partida `i` usa `semente_partida(seed, i)`; a mesma configuração dá as mesmas
  partidas com qualquer quantidade de fios.

```rust
use agents::playtest::{PlaytestConfig, executar};

let mut cfg = PlaytestConfig::new("meu_projeto");   // cena inicial, 128 partidas de até 120 s
cfg.cena = Some("cenas/fase1.scene.ron".into());
cfg.partidas = 128;
let rel = executar(&cfg)?;
println!("{}", rel.texto());
```

Outros campos de `PlaytestConfig`: `tempo_max_s`, `estrategias`, `seed`, `seed_mundo`,
`variar_seed_mundo`, `passos_aquecimento`, `perfil`, `jogador`, `passos_por_decisao`,
`celula_calor`, `parado_minimo_s`, `salvar_replays`, `intervalo_verificacao`, `pasta_saida`,
`threads` (0 = todos os núcleos), `gerar_png`. `executar_com(cfg, &controle)` acompanha e
cancela; `jogar_uma(cfg, i)` roda uma partida só.

Onde roda:

- **Editor**: aba "Teste de fase" (`crates/editor/src/paineis/ia.rs`): partidas sobre a cena
  autoral atual, relatório, bloqueios e as partidas problemáticas abertas como replay passo a
  passo.
- **CLI** (**beta**): `evengia playtest [projeto] [--todas] [--min-vitorias 20]`, com relatório em texto ou
  JSON e código de saída 1 se o critério não for cumprido; `--so-analise` faz só a análise estática
  ([COMO-RODAR.md §5.3](COMO-RODAR.md#53-cli-evengia)).
- **MCP**: `ia_playtest` e `experimento_iniciar` com `tipo: "playtest"` (`docs/MCP.md` §6.11).
- **No jogo de verdade** (`playtest::real`): um robô aperta teclas e percorre menus procurando erro de C#,
  jogo que fecha, tela congelada e menu sem saída. Não prova que a fase pode ser vencida.
- **Exemplos**:

```powershell
cargo run -p agents --release --features construcao --example playtest_fase [partidas]
cargo run -p agents --release --features construcao --example playtest_impossivel [partidas] [porta|ilha|ambas]
cargo run -p agents --release --features construcao --example experimentos_demo
```

`playtest_fase` joga a fase de exemplo do `game` (128 partidas) e confere que a mesma semente dá
a mesma partida e que o replay reabre numa engine nova com o hash idêntico; `playtest_impossivel`
mostra a análise estática e as partidas acusando duas fases impossíveis; `experimentos_demo` roda
teste, eras, neuroevolução e ES em segundo plano (`agents::experimentos`).

### 14.2 Construção assistida por IA

Feature `construcao` (`crates/agents/src/builder/`; contrato: `docs/CONTRACTS.md` §1, §7 e
§11). Um pedido em texto ("vila ribeirinha com ponte quebrada e uma missão de resgate") vira um
**rascunho de fase** (`Rascunho`): uma lista de mudanças propostas (`MudancaProposta`), cada uma
uma operação do compositor (`world::SceneOp`; as de regras de jogo são `SceneOp::Jogo` com um
`game::GameOp`) com descrição e categoria, que o autor aceita ou descarta uma a uma.

- **`construir(pedido, ctx, backend)`**, com `Backend::Regras` (planejador local por regras,
  `builder/regras.rs`: palavras-chave em português, sem LLM), `Backend::Motor` (só o motor-llm,
  `builder/motor.rs`: prompt com o catálogo de operações de `builder/catalogo.rs`, os prefabs e
  materiais do projeto e o estado da cena; resposta JSON validada contra o esquema e ensaiada numa
  cópia da cena; se falhar, pergunta de novo mostrando os erros) e `Backend::automatico()` (o
  motor-llm se estiver aberto e acertar, até 3 rodadas de reparo; senão as regras, com aviso).
  Pelo motor-llm valem o fiscal e o teto do projeto (§10.2).
- **`aplicar(handle, rascunho, selecao, agrupamento)`**: aplica as mudanças escolhidas
  (`Selecao::{Marcadas, Todas, Indices}`) com autor `ai-builder` (`world::Author::AiBuilder`);
  `Agrupamento::UmPorOperacao` (padrão) cria um passo de desfazer por mudança,
  `Agrupamento::PassoUnico` junta todas num `SceneOp::Lote` (se uma falha, nenhuma fica).
- **`validar`** (`builder/validacao.rs`): análise do jogo sem erros, ao menos uma vitória e uma
  derrota alcançáveis pelas regras e pela navegação, e um teste automático curto (§14.1)
  mostrando as duas acontecendo.

Onde roda: a aba "Construção por IA" do editor (`crates/editor/src/paineis/ia.rs`; a mudança
desfeita com Ctrl+Z volta a pendente), as ferramentas MCP `ia_rascunho_fase` e
`ia_rascunho_aplicar` (`docs/MCP.md` §6.11; estas aplicam com autor `claude`) e os exemplos:

```powershell
cargo run -p agents --release --features construcao --example builder_vila [pedido]
cargo run -p agents --release --features construcao --example builder_motor_simulado
```

`builder_vila` usa o motor-llm se estiver aberto (senão as regras, e diz qual), aplica, desfaz e
refaz, salva, valida e roda um teste curto; `builder_motor_simulado` prova o caminho do LLM com um
motor-llm simulado no próprio processo (primeira resposta inválida, reparo, segunda válida).

---

## 15. Solução de problemas

| Sintoma | Causa provável | O que fazer |
| --- | --- | --- |
| `politica_no_jogo` diz "sem …criatura.onnx — rode antes o exemplo fase2_criatura" | Política não treinada, ou treinada com outro `CARGO_TARGET_DIR` | Rode `fase2_criatura` com o mesmo `CARGO_TARGET_DIR` |
| Política na cena não mexe o corpo | Mundo sem `PolicyExtension` (os executáveis a instalam; programas próprios precisam pôr `agents::politicas::fabrica()` no `EngineConfig`: §8.2), controlador sem `ia:`/`.onnx`, caminho errado ou rede que não serve ao corpo | Confira o log ("política '…' não serve para o corpo …"); use o mesmo corpo, modo e sentidos do treino |
| Treino muito lento | Perfil completo, build de depuração | Use `--release` e o perfil de treino (`carne`/`espacamento_carne` 0,08) |
| `--retomar` recomeçou do zero | Checkpoint de outro modo (`criatura_checkpoint_<modo>.json`) ou de outra pasta de saída | Passe o mesmo modo e o mesmo `CARGO_TARGET_DIR` |
| `gpu_lote` diz "sem GPU (…): fica só a CPU" | Nenhum adaptador wgpu disponível | Esperado em máquinas sem GPU; tudo funciona na CPU |
| Hash com GPU diferente do hash com CPU | Arredondamentos da GPU (~1e-7 por passo) | Esperado; use `Inferencia::Cpu` para comparar execuções |
| `ImportError` ao importar `evengia_gym` | `.pyd` fora do `sys.path` ou não renomeado | Copie `evengia_gym.dll` como `evengia_gym.pyd` para uma pasta do `sys.path` |
| `gymnasium_env` dá `ImportError` | `gymnasium`/`numpy` não instalados | `pip install gymnasium`, ou use `evengia_gym.Env`, que já segue a API do Gymnasium |
| `ValueError: parâmetro inválido: parâmetro desconhecido "…"` | `kwargs` fora da lista do ambiente | Ver §2.2 |
| "motor-llm indisponível" | Motor fechado, pipe/porta diferentes | Abra o motor; confira `MOTORLLM_ENDERECO`. A engine funciona sem ele |
| "… não roda comprovadamente neste computador, e esta ligação … não tem o livro de gastos" | `Motor` sem `Fiscal` (programa próprio) | Instale `estudio::fiscal_do_projeto`, ou escolha um modelo local |
| "endereço do motor-llm inválido: … não é desta máquina" | `MOTORLLM_ENDERECO` com host remoto | Só `pipe://…`, `tcp://127.0.0.1:…`, `tcp://localhost:…` ou `tcp://[::1]:…` |

---

## 16. Referências no código

| Tema | Arquivo |
| --- | --- |
| Visão geral do crate | `crates/agents/src/lib.rs`, `crates/agents/Cargo.toml` |
| Interface de agente | `crates/agents/src/env.rs` |
| Ambientes e registro | `crates/agents/src/envs/mod.rs`, `pendulo.rs`, `carrinho.rs`, `corpo_env.rs` |
| Lote e memória compartilhada | `crates/agents/src/vec_env.rs`, `crates/agents/src/shm.rs` |
| Rede, neuroevolução, ES, seleção | `crates/agents/src/policy.rs`, `neuro.rs`, `es.rs`, `selection.rs` |
| Pools | `crates/agents/src/pool.rs` |
| Agente de corpo | `crates/agents/src/corpo.rs` |
| ONNX | `crates/agents/src/onnx.rs`, `proto/onnx/onnx.proto` |
| Políticas no jogo | `crates/agents/src/politicas.rs` |
| GPU | `crates/agents/src/gpu.rs` |
| Genoma, cultura, eras | `crates/agents/src/genome.rs`, `culture.rs`, `eras.rs`, `eras_mundo.rs` |
| motor-llm | `crates/motor/src/`, `proto/motorllm/v1/motorllm.proto` |
| Agente que cria jogos | `crates/estudio/src/`, `crates/editor/src/paineis/chat/` |
| Livro de gastos | `crates/mcp/src/consentimento.rs` |
| Python | `crates/agents-py/src/lib.rs`, `crates/agents-py/python/exemplo_gym.py` |
| Controladores de corpo (`ia:`) | `crates/world/src/ext/corpos.rs` |
| Teste automático de fases | `crates/agents/src/playtest/` |
| Construção assistida por IA, experimentos | `crates/agents/src/builder/`, `crates/agents/src/experimentos/`, `crates/mcp/src/engine/ia.rs`, `crates/editor/src/paineis/ia.rs` |
| Análise estática de fases | `crates/game/src/analysis.rs` |
| ModBridge | `crates/api/src/modbridge/`, `proto/modbridge/v1/control.proto`, `proto/modbridge/v1/common.proto` |
