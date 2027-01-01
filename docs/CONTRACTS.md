# Evengia — Contratos entre módulos

Fonte da verdade para quem implementa um módulo: nomes, formatos, endereços e fronteiras do código
atual (versão 2). Como as peças funcionam por dentro está em [`ARQUITETURA.md`](ARQUITETURA.md); os
campos de cada arquivo, em [`FORMATOS.md`](FORMATOS.md).

## 1. Módulos e dependências

As dependências só apontam para baixo. Um módulo nunca importa um que esteja acima dele. A coluna da
direita é o `[dependencies]` de cada `Cargo.toml` (sem as de teste).

| Crate (pasta `crates/`) | Responsabilidade | Depende de |
| --- | --- | --- |
| `pastas` | Onde ficam os dados do usuário (`EVENGIA_DADOS`, `portatil.txt` ou `%APPDATA%\Evengia`); só ela procura a pasta. Em desenvolvimento, a árvore de que o programa foi compilado | nada da engine |
| `sim-core` | Partículas, restrições, solver XPBD (CPU de referência + GPU), sono, passo, determinismo | nada da engine |
| `materials` | Tabelas de material (RON), transições, compostos, recarga a quente | `sim-core` |
| `visual` | Malha, material PBR, textura, esqueleto, clipe e formas de expressão (só dados) | `sim-core` |
| `rigid` | Corpos rígidos, juntas, personagem e veículo sobre o Rapier, em 3D e 2D | `sim-core`, `visual` |
| `blender` | Localizar, abrir e comandar o Blender pelo add-on próprio | `visual` |
| `motor` | Cliente gRPC do motor-llm: conversa, imagem, 3D, voz, transcrição, música, efeitos, modelos | nada da engine |
| `sim-lod` | Níveis de detalhe, regiões, agregação, streaming | `sim-core`, `materials` |
| `nav` | Campos de navegação, caminhos 2D/3D, rotas no agregado | `sim-core`, `materials`, `sim-lod` |
| `bodies` | Esqueleto, músculos (Hill), carne, gerador de corpos, equilíbrio, sensores, animação como alvo | `sim-core`, `materials` |
| `generators` | SDF, terreno, árvores, rochas, construções, `ParticleAsset` | `sim-core`, `materials`, `bodies` |
| `import` | Modelos com malha (GLB, glTF, FBX, OBJ, `.blend`), `.mhm`, `.osim`, voxelização, caches, observador de arquivos | `sim-core`, `materials`, `bodies`, `generators`, `visual`, `blender` |
| `world` | Cena autoral, `World` e extensões, quadro publicado, snapshot, replay, clima, prefabs, projeto, histórico de edição | `sim-core`, `materials`, `sim-lod`, `bodies`, `generators`, `import`, `visual`, `rigid` |
| `game` | Regras da fase: gatilhos, objetivos, combate, inimigos, sobrevivência, corrida, sensores, diálogo, controles | `world`, `bodies`, `sim-core` |
| `ui` | Interface do jogo em `*.ui.ron` | `world` |
| `render` | wgpu: partículas, superfícies, modelos, sprites, emissores, luzes, câmeras, depuração | `world`, `visual`, `import`, `bodies`, `generators`, `materials`, `sim-core` |
| `audio` | Sons físicos e de regra, música dinâmica, vozes, mixagem | `world`, `materials`, `sim-core` |
| `api` | `Engine` em processo, gRPC local, memória compartilhada, navegação no mundo, adaptador do ModBridge | `pastas`, `world`, `game`, `nav`, `sim-lod`, `sim-core` |
| `exportar` | Exportação do jogo para Windows, procedência e licenças | `world`, `import` |
| `agents` | Agentes, neuroevolução, ONNX; com `construcao` (padrão), teste de fases e construção assistida | `sim-core`, `bodies`, `world`, `materials`, `sim-lod`; opcionais: `motor` (`llm`), `api`, `game`, `nav` (`construcao`) |
| `agents-py` | Módulo Python `evengia_gym` | `agents` |
| `runtime` | Bin `evengia-runtime` (feature padrão `jogo`) e a biblioteca `runtime::controle`, o protocolo do canal de controle, que não depende de crate da engine | com `jogo`: `render`, `audio`, `game`, `api`, `scripts`, `agents`, `world`, `ui`, `sim-core`, `exportar`, `import`, `motor` |
| `mcp` | Servidor MCP, permissões, tarefas longas, desfazer de arquivos, livro de gastos | `api`, `scripts`, `world`, `game`, `ui`, `materials`, `bodies`, `generators`, `audio`, `sim-core`, `runtime` (só a biblioteca), `exportar`, `visual`, `blender`, `import`, `motor`; opcional: `agents` (`ia`, padrão) |
| `estudio` | Agente que cria jogos: conversa, ferramentas, orçamento, verificação | `motor`, `mcp`, `api`, `world`, `agents` |
| `exemplos-verif` | Verificação dos exemplos e dos modelos de jogo; tocador de `*.partida.ron` | `pastas`, `import`, `world`, `game`, `api`, `ui`, `materials`, `audio`, `agents`, `generators`, `sim-core`, `sim-lod` |
| `editor` | Bin `evengia-editor` | `render`, `api`, `scripts`, `world`, `game`, `import`, `materials`, `motor`, `blender`, `estudio`, `mcp`, `ui`, `audio`, `exportar`, `runtime` (só a biblioteca), `agents`, `sim-core`, `generators` |
| `cli` | Bins `evengia` e `evengia-mcp` | `api`, `scripts`, `mcp`, `exportar`, `motor`, `estudio`, `exemplos-verif`, `agents`, `world`, `game`, `render`, `generators`, `sim-core` |
| `scripts` | Scripts do jogo no processo: C# (hostfxr), Lua e TypeScript ([CONTRATO-SCRIPTS.md](CONTRATO-SCRIPTS.md)) | `api`, `world` |
| `scripting/` (C#) | Host Roslyn com hot reload (`Evengia.ScriptHost`) e SDK (`Evengia.Sdk`) | carregado por `scripts` |

Regras:

- `sim-core` não conhece render, editor, jogo nem IA e roda sozinho headless.
- `render` e `audio` só leem o quadro publicado (§15); nenhuma lógica de jogo ou simulação mora neles.
- Tudo que scripts, IA, editor, ModBridge e MCP fazem passa por `api`. Se algum precisar de algo,
  vira chamada da `api`, não acesso direto ao `world`.
- Toda IA de linguagem e de geração passa por `motor`. `agents::llm` é reexportação de `motor::llm`.
- `mcp` e `agents` não podem depender de `estudio` (fecharia um ciclo).
- Formatos de arquivo têm número de versão e leitura conferida (§18).
- Bevy fica só na casca: o editor usa `bevy_ecs` para o seu modelo de entidades de interface;
  janela e app vêm do `eframe` (winit + wgpu).
- Dependências externas só pelo `[workspace.dependencies]` do `Cargo.toml` da raiz. Licença
  permissiva; nada de GPL ligado à engine (o add-on do Blender é GPL e roda em outro processo).

## 2. Convenções

- Unidades SI: metros, quilogramas, segundos, newtons; temperatura em °C; ângulos em radianos no
  código e em graus só em câmeras e dados de autor.
- Eixos: Y para cima, mão direita. Modo 2D: plano travado em `z = plane_z` (0), X horizontal,
  Y vertical; toda partícula tem `z = plane_z` e `vz = 0`.
- Determinismo: nada de `HashMap`/`HashSet` com iteração que afete o resultado (use `BTreeMap`,
  `Vec` ordenado ou `IndexMap`); nada de relógio do sistema na simulação; todo sorteio sai de
  `sim_core::DetRng`. Paralelismo só onde a ordem das somas é fixa.
- Texto de interface, logs, comentários e documentação em português do Brasil.
- Sem `unwrap()` em caminho de usuário (arquivos, rede, entrada); erros com `thiserror` nos
  crates de biblioteca e `anyhow` nos binários.
- Validação de uma mudança: a regra 6 do `AGENTS.md` e, se mexeu neles, o validador de esquema dos arquivos
  (`evengia validar`, apelido `validate`).
- Frente de modelos, personagens, veículos e câmeras: **-Z**. O importador vira o glTF (frente +Z).
  Os corpos simulados do `bodies` continuam com a frente em +X no referencial deles.
- Testes: unitários em módulos `testes` (`#[cfg(test)]`), integração e aceite em `crates/<crate>/tests/`
  (critérios do solver em `crates/sim-core/tests/aceite.rs`), tudo em `cargo test --workspace`.
  Cada módulo continua entregando exemplos executáveis (`cargo run -p <crate> --example ...`)
  que montam a cena da fase; os projetos de exemplo são conferidos por
  `cargo run -p exemplos-verif --release --example verificar_projetos` (inclusive os modelos de jogo).
- **Nunca abrir laço paralelo com trava na mão** (`Mutex`, `RwLock`, `OnceLock::get_or_init`, `LazyLock`). Enquanto
  espera o próprio laço, a thread do rayon pega trabalho de outro; se ele pedir a mesma trava, ela para para sempre e
  leva as outras. Calcule fora da trava e só guarde com ela, e prepare antes do laço o que é montado na primeira
  consulta (ex.: a grade de vizinhança, `SpatialGrid::montar_agora`). Teste de concorrência tem prazo: falha, não pendura.

## 3. `sim-core`

Tipos públicos: `Sim`, `SimConfig`, `Dim`, `Particles`, `ParticleDesc`, `BodyId`, `Constraints`,
`MaterialId`, `MaterialTable`, `Phase`, `StaticCollider`, `ColisorMovel`, `CampoDistancia`,
`ImpulsoColisor`, `ForceField`, `SimEvent`, `SimMetrics`, `DetRng`, `Transform`, `Aabb`.

- `Sim::step()` avança `config.dt` em subpassos, em ordem fixa ([ARQUITETURA §4.4](ARQUITETURA.md)).
  O solver é Gauss-Seidel por cores (coloração gulosa determinística), o mesmo na CPU e na GPU.
- `Sim::state_hash()` compara execuções bit a bit. `Sim` é `Serialize`/`Deserialize`.
- **Motor** (`sim.motor`): CPU ou GPU é **estado** da simulação. `Sim::escolher_motor` mede as duas em
  cópias da cena ao abrir (abaixo de 1500 partículas vivas, CPU) e grava a escolha no snapshot e no
  replay, e os dois voltam nele, sem medir de novo; `definir_motor` a impõe. Quando a placa também
  desenha, a GPU só vence com folga (`FOLGA_DIVIDIDA`), e o `api` guarda a medida no cache da máquina: a
  mesma cena abre sempre com o mesmo motor (`usar_medida`). Em jogo só muda por erro
  da GPU, com registro no log e o evento `simulacao.motor_trocado`. CPU e GPU não dão o mesmo
  resultado bit a bit: replay gravado na GPU e aberto sem ela roda na CPU e diz isso
  (`ReplayReport::outro_motor`).
- **Longe da origem**: durante o passo, cada grupo de partículas fica relativo a um centro perto dele
  (`sim_core::salas`), com os colisores e os alvos junto. No fim, `particles.pos` volta ao mundo e o que o `f32` de lá não
  guarda fica em `particles.resto`, que vai no save e no hash: a física a 3 km é a da origem. Quem lê ou escreve
  `particles.pos` não precisa saber disso. Até 128 m da origem as contas são feitas direto nas posições do mundo. No
  solver (CPU e WGSL), posição só se compara com outra da mesma sala; o que é do mundo (vento, limites, posição publicada
  para o desenho) soma o centro. Sono, eventos e resposta dos colisores móveis rodam fora desse trecho, no mundo.
- **Quem muda o resultado da simulação sobe `sim_core::REVISAO_FISICA`**, em qualquer crate, no mesmo
  commit: solver, colisão, nível de detalhe, tudo o que faça a mesma cena com as mesmas entradas dar outro
  estado. O replay a guarda; tocado em outra revisão, ele roda e avisa que pode divergir
  (`ReplayReport::outra_fisica`), no Studio, no MCP e no gRPC. Desenho e desempenho não contam.
- **Volta do nível reduzido** (`sim_lod::reduced`, `sim_lod::separar`, `sim_lod::volta`): o que estava parado
  volta exatamente a onde estava; o que andou volta com o mesmo arranjo e, se for líquido, se assenta antes de
  entrar no mundo. A região sobe logo para o nível ativo com corpos, construções e grãos parados. O resto do
  material solto é calculado numa tarefa e entra num passo marcado pela quantidade de partículas, de 12 a 24
  passos depois; se a conta não terminou, a simulação espera. Até lá ele se vê como estava longe
  (`LodExtension::regioes_voltando`), e quem soma massa conta com ele. O save guarda o resultado da conta.
  Defeito conhecido: água funda e agitada, com gotas de tamanhos misturados, ainda respinga (até 4,3 m/s no
  teste, contra 2,6 m/s sem ter ido longe).
- **Regiões reduzidas avançam numa tarefa**, entre dois passos marcados (`LodPolicy::reduced_every`), e sempre na
  CPU: motor escolhido pelo relógio só no `Sim` principal. Cada uma simula junto cópias livres da água das
  vizinhas que está perto da divisa, e a que cruza troca de região (ou entra no `Sim` principal, se a do lado é
  ativa). Quem mexe numa região no meio do avanço o perde; por isso as soltas só são recolhidas no passo marcado.
  A nascente conta a água de longe como ocupando a boca dela. O save guarda o avanço em andamento.
- **Teste de determinismo fixa o motor** com `definir_motor`. A medida usa o relógio, e duas aberturas
  da mesma cena podem escolher motores diferentes.
- **GPU** (feature `gpu`): um `GpuSolver` por `Sim`, buffers permanentes, envio só do que mudou. A
  leitura tem atraso fixo de um passo: cada `step` aplica o passo lançado no anterior e lança o próximo.
- **Dispositivo**: `sim_core::gpu::Contexto`, dividido com o render por
  `Contexto::definir_compartilhado`, chamado **antes** de abrir a cena. `Sim::posicoes_gpu(passo)`
  devolve o buffer de posições (`vec4`: xyz e raio).
- **Sono** (`SimConfig::sono`): ilhas de partículas ligadas ou em contato dormem depois de
  `tempo_sono` (0,5 s) abaixo de `limiar_sono` (0,03 m/s) e acordam por contato, força, calor, edição ou colisor móvel.
  Gota, grão ou pedra soltos só acordam a estrutura em que batem se o impulso, somado ao dos outros do mesmo passo, dá
  à peça atingida (a massa dela a até 0,6 m do ponto) `wake_speed`, no líquido, ou duas vezes `limiar_sono`, no sólido:
  a chuva não acorda a casa, uma pedra e uma enxurrada, sim. Quem dorme preso a outros se molha, seca e
  troca calor com as vizinhas sem acordar (`solver::thermal`, a cada 16 passos); uma diferença de mais de 20 °C ainda acorda.
- **Construção nasce assentada** (`world::assento`): a que se apoia só na própria fundação cede ao peso fora do quadro, no
  mesmo solver da CPU, e entra já na pose de repouso e dormindo, inteira: mesmas peças, ligações e reações. Ao abrir a
  cena, isso faz parte da montagem; ao chegar perto, roda numa tarefa e entra num passo marcado (`ATRASO_ASSENTO`).
  Casas iguais dividem a conta. A que encosta no terreno, rompe ou não para assenta à vista. Quem monta corpo à parte e
  o entrega parado usa `Sim::continuar_dormindo_juntas`.
- **Vento e sono**: acima de `VENTO_FORTE_MS` (9 m/s), a estrutura presa ao chão acorda antes do passo em que a rajada chega;
  a solta, em até 8 passos, e só se o vento empurra alguma partícula dela com mais de 20% do peso.
- **Subpassos por corpo**: `Sim::definir_subpassos(corpo, n)`, em vez de subir os da cena inteira.
  O corpo rígido em que algo rápido bate guarda os subpassos da batida por mais 0,1 s enquanto se move
  (`ParticleFlags::BATIDA`, vai no save): devolvido logo aos do mundo, um muro alto balançava o dobro e tombava.
  Limite: a 44 m/s o muro do teste (0,4 m de base, 0,8 m de altura) ainda tomba na CPU, e com tudo a 32 subpassos inclina
  14,4 graus e fica de pé. A 42 m/s ele inclina 13,6 graus, contra 10,6 (na placa, 13,3 contra 10,0).
- **Colisores móveis**: `sim.moveis` antes do passo, na pose do início dele; a resposta sai em
  `sim.impulsos`, um por `chave`, já com empuxo e arrasto. Forma côncava entra por `campo`
  (`CampoPosto` sobre um `CampoDistancia`). O líquido que toca um pé
  (`ColisorMovel::pe`) sai no máximo com a velocidade dele; quem flutua não usa essa regra.

**Quem nasce enterrado sai sem ganhar velocidade.** A partícula de um corpo criada, editada ou despertada ganha a marca
`ParticleFlags::POSTA`. Se está dentro de um colisor parado, ele a põe para fora sem lhe dar velocidade nem giro, e o
atrito dela vale só pelo que o peso e as pancadas apertam. Num corpo rígido a marca é do corpo inteiro: acaba quando
ninguém está mais que 1% do raio para dentro, ou em 1 s, contado em subpassos só enquanto ele está acordado. Vai no save;
save antigo, sem ela, abre como antes. Colisor que anda segue a mesma regra enquanto se move, sem marca.

**Quem é posto dentro de outro corpo sólido sai a até 1 m/s.** No primeiro subpasso, quem tem a marca e já está
sobreposto a outro corpo ganha também `ParticleFlags::ENTRE` (o corpo rígido inteiro). Enquanto ela durar, a correção de
posição do par o afasta, por subpasso, no máximo o maior entre 1 m/s, a separação que ele já tinha e o quique; o empurrão
é igual dos dois lados, e o atrito segue o da sobreposição inteira. Ela acaba quando os corpos se separam, ou junto com
`POSTA`. Batida comum nunca a ganha e segue como antes.

**Peças de um corpo só não se lançam.** Tábuas e pregos de uma construção com escala desigual nascem uns dentro dos outros
(ligados a menos que a soma dos raios, com mais de `PECA_DENTRO`, 10% do raio, de sobra). Entre esses, no mesmo grupo rígido, a
sobreposição é sempre desfeita a até 1 m/s: de uma vez, ela gastava as ligações da estrutura parada até rompê-las. O pedaço que
se parte deles nasce com `POSTA` e `ENTRE` e sai de dentro dos outros no mesmo ritmo; o prazo de 1 s só começa quando ele já
saiu. Construção sem peças encavaladas não muda.

**Corpo parado na ladeira fica parado.** O atrito com colisores parados age em cada partícula que toca, e o que ele não
consegue passar à forma rígida é completado no corpo inteiro no fim do subpasso, até o que sobra do atrito estático do
apoio e sem passar do peso do corpo (`segurar_grupos`, `k_vel_segura`). Abaixo do ângulo de atrito o corpo não desce e dorme; acima, desliza com o
atrito de cada partícula, e tombar e rolar não mudam. Vale para colisor parado e corpo sem a marca `POSTA`: quem acabou de
ser posto só é seguro depois que ela acaba. Veículo do `rigid` sem comando segura também o que a gravidade lhe dará no passo.

Limites conhecidos, medidos em 25 e 26/12/2026:

- um colisor criado em cima de um corpo que já existia não marca o corpo;
- a sobreposição que se forma jogando ainda vira velocidade: um bloco de 50 kg que cai a 8 m/s em cima de quem está saindo
  volta a 4,3 a 9,5 m/s (sem a marca, 14 a 20);
- quem ainda está dentro do outro 1 s depois (mais de 1 m de sobreposição, ou sem espaço para sair) perde a marca e volta
  a ser lançado;
- entre corpos rígidos o quique não segue o material: 50 kg a 15 m/s com restituição 0,5 (certo: 7,5 m/s) se afastam a
  5,7 a 7,9 m/s de outro de 50 kg e a 1,0 a 3,5 de um de 500; com restituição 0, a 7,6 a 8,5 e 1,6 a 6,2;
- com 4 subpassos, um corpo de 500 kg a 40 m/s atravessa um de 50 kg; com 24, não;
- as partículas de um corpo rígido se encostam, e o arredondamento decide quais contam como contato. Com o atrito do chão
  isso leva o corpo para o lado enquanto sai: num bloco de 5 m de altura, até 9,8 mm no caminho e 4,5 mm no fim, no
  mesmo rumo que sem a marca (8,9 mm no fim). Sem contato entre partículas do mesmo corpo é zero, e sem atrito não
  passa de 0,1 mm;
- num subpasso, pelo mesmo motivo, CPU e GPU podem diferir 0,96 m/s numa partícula e 0,0008 m/s no giro do corpo, dentro
  do que a CPU difere dela mesma (3 e 0,006 m/s); a velocidade média difere menos de 0,0001;
- parado numa ladeira que o atrito segura, um corpo rígido acordado ainda desce até 0,8 mm por segundo com 4 subpassos; com o
  sono ligado ele dorme em menos de 1 s. Folha solta que balança pode manter acordada a árvore caída.

**Água rasa.** A camada de gotas encostada em algo sólido por baixo se mantém junta (`FILM_PULL`, até `FILM_REST` contatos)
e freia nele como uma lâmina, em vez de virar gotas soltas que correm para longe: uma parte por `v²` (`FILM_DRAG`) e uma
viscosa (`FILM_FRICTION`), proporcional a `v / H²`. `H` é a altura da água ali, medida pela pressão, e por isso a viscosa
some em água funda. Vale para líquido sem limite de escoamento nem elasticidade; a lama tem a coesão dela. A água que
desaba fecha a poça. Limite conhecido: a partir de umas 500 gotas de 5 cm num bloco alto, ela ainda pode fechar em anel.

**Batida em água.** Quem bate a mais de `wake_speed` numa gota que dorme passa por ela naquele passo e a acorda; ela
responde no seguinte, com a massa dela. Desfazer a sobreposição da batida não a lança: ela sai no máximo a
`DEPENETRATION_SPEED` (1 m/s) de quem bateu, ou ao que a restituição der, se for mais.

**Batida em grãos.** Desfazer uma sobreposição afasta um grão a no máximo `GRAIN_SLACK` (0,3 m/s) do que ele toca, ou ao
que a restituição der, se for mais. E a soma dos contatos não o faz subir mais depressa do que a maior das batidas faria
sozinha, nem correr para os lados, se ele só toca grãos e colisores: um grão não sobe mais rápido do que caía, e a carga
de um recipiente que bate no chão fica dentro dele. Contra um corpo solto o empurrão para os lados não é cortado, para
não perder quantidade de movimento. Limite conhecido: um recipiente cheio e solto em cima de uma camada rasa de areia às vezes afunda
nela aos poucos. O corpo rígido que a areia empurra também não passa dela no rumo em que ela vai, nem quando os grãos o
apertam de través.

Limite conhecido: a água num recipiente que bate no chão não ganha energia, mas respinga mais do que devia, com 3 a 13 de
125 gotas para fora, contra 0 a 2 num recipiente fixo (`agua_do_cocho_nao_respinga_no_pouso`, desligado).

**Massa da água e balanças.** Uma partícula sem massa dada tem a da esfera dela (`4/3 π r³ × densidade`: água de
raio 0,1 m, 4,19 kg), mas ocupa no nível do líquido um cubo de lado `2r` (8 litros), 1,9 vez mais. No seco, um
recipiente sente a **massa das partículas**, como sente a da areia: calibre balanças, cochos e contrapesos por
ela. Num recipiente que boia, o que está dentro conta pelo **cubo**, a mesma conta do empuxo de fora; assim o
barco afunda quando enche. Só retém água e ar o vão fechado por baixo e pelos lados, até a borda mais baixa na
direção atual do corpo; vale para campo de distância e para corpo de várias formas (`Decomposto`), com furos
menores que 1/28 do maior lado contando como fechados.

## 4. `materials`

- Arquivo `*.material.ron`, um material por arquivo (`MaterialDef`, com `version: 1`).
  Biblioteca padrão em `assets/materials/`; materiais do projeto em `<projeto>/materiais/`
  (substituem os padrão de mesmo nome).
- O que a engine não conhece num `*.material.ron`:

  | Caso | O que acontece |
  |---|---|
  | campo desconhecido | aviso com arquivo, linha e campo; o resto do arquivo vale |
  | nome a uma letra (ou duas vizinhas trocadas) de um campo que existe | arquivo recusado |
  | `version` mais nova | arquivo recusado |
  | valor inválido | arquivo recusado |

  Os avisos e recusas aparecem em Problemas no Studio, na faixa de erros do jogo de desenvolvimento e no
  `evengia validar` (código `material-campo-desconhecido` para os dois primeiros casos); no jogo exportado,
  só no registro. Com um campo desconhecido, o jogo não é exportado, e nenhuma ferramenta regrava o arquivo
  por cima, porque o campo se perderia. Nos pontos de `rheology`, o engano
  de digitação também só avisa, com o ponto e a linha, e o resto da curva vale: a engine sempre ignorou esse
  engano ali, e recusar agora faria um material que abre deixar de abrir. A exportação é recusada do mesmo
  jeito. (Até o `RheologyPoint` do `sim-core` recusar o que não conhece, esses campos seguem sem aviso.) Compostos e regras com campo desconhecido são recusados.
- Transições em `*.rules.ron` (`assets/rules/transicoes.ron`): `gelo → agua` a 0 °C,
  `madeira + calor > ignição → brasa + fumaça`, `terra + umidade > 0,4 → lama` etc.
- Fogo na copa (seção `queima` da `folha`; `crates/world/tests/copa_em_chamas.rs`): acesa num ponto de 0,8 m,
  a copa seca queima inteira, e a cinza e a queda seguem a ordem do fogo, com partículas até 0,2 m umas das outras
  (a 0,4 m, o fogo pode parar no meio da copa do carvalho). Verde ou na chuva, com uma tocha encostada por 5 s, ela queima só em parte (até
  metade; no pinheiro, pela resina, até três quartos) e apaga sozinha. A 8 m, sem vento, a árvore ao lado não pega.
- Compostos em `*.composite.ron`: camadas por profundidade (`casca`/`cerne`;
  `pele`/`gordura`/`musculo`).
- Prefixo `mb:` vindo de Blender/MPFB é removido; nome sem tabela → `desconhecido` (id 0, rosa).

## 5. `bodies`

Tipos de definição em `bodies::def` (`BodyDef`, `BoneDef`, `JointDef`, `MuscleDef`,
`FleshDef`, `BodyParams`, `Species`). Corpos em RON: `*.body.ron`.

## 6. `generators` e `import`

- `generators::ParticleAsset`: paleta de materiais por nome, partículas locais, ligações, grupos
  rígidos, corpos e marcadores. Spawn com `Transform`.
- **Partículas**: cache `<projeto>/.evengia/cache/particles/<blake3>.evpart` (postcard + zstd,
  cabeçalho `EVPA`), invalidado pelo hash da origem e pelas versões do asset e do importador.
- **Modelos com malha** (`import::modelo`): `carregar(raiz, caminho) -> Arc<visual::Modelo>`. GLB e
  glTF são lidos direto; FBX, OBJ e `.blend` são convertidos pelo Blender; `forma:<nome>` é gerada.
  Cache `<projeto>/.evengia/cache/modelos/<blake3>.evmodelo`. O que não cabe no formato vira aviso.
- Nomes com significado: nó terminado em `_col` é só colisor; `_lod1`, `_lod2`... são níveis de detalhe
  prontos; nó com `evengia_tipo` (ou `evengia_type`) é marcador e não é desenhado.
- `import::BancoModelos` guarda modelos e `*.visual.ron` com recarga a quente.
- `EntityKind::Asset` voxeliza o GLB em partículas; `EntityKind::Modelo` nunca voxeliza.

## 7. `world`

- Cena autoral `*.scene.ron` e prefab `*.prefab.ron` (formato 2). A seção de regras de jogo é genérica
  no `world` (`Scene<G>`) e tipada no `game`.
- Snapshot `*.evsnap` (`EVSN`) e replay `*.evreplay` (`EVRP`): cabeçalho legível sem abrir o corpo,
  corpo postcard comprimido com zstd.
- Operações do compositor: enum `world::edit::SceneOp` (serde, JSON na `api`), cada uma com
  desfazer; histórico com autor (`user`, `claude`, `script`, `ai-builder`).
- Extensões padrão, nesta ordem: `materiais`, `assets`, `corpos`, `rigidos`, `rio`, `lod`, `passagens`, `repouso`, `mata`,
  `memoria`; depois as da `api`
  (`jogo`, `api`, `nav`) e as extras.
- **Memória do mundo** (extensão `memoria`, `world::ext::memoria`): o que aconteceu com cada pedaço de chão e se apaga com
  o tempo. Blocos de 4 m com células de 12,5 cm, criados só onde algo aconteceu e apagados quando tudo neles volta ao
  normal: onde nada aconteceu, custo zero.
  - O conteúdo é por **camada** com nome (`CamadaDef`): tipo do valor (`Nivel`, 0..1, ou `Rumo`, um vetor no plano com
    comprimento de 0 a 1), tempo em que some e teto de blocos. O bloco só guarda as camadas que têm algo nele.
  - Camadas da engine: `deitado` (para onde e quanto o que cresce está deitado), `prensado` (o quanto disso não levanta;
    vem da pressão do contato e some em minutos) e `pisoteio` (a trilha; some em dezenas de minutos). Escrevem nelas pés,
    pneus, corpos e partículas de corpos que passam, explosões e jatos de ar. Quem anda longe, só pela navegação, não
    marca. **Só destas três camadas**: valem em terreno que cria vegetação e no que passa a até 35 cm do chão. As outras
    não herdam nenhuma das duas regras: quem escreve decide onde.
  - Leitura: `World::memoria_em(ponto, camada)` e `Memoria::em` no Rust; `memoria_em(p, camada)` em `common.wgsl`, com
    `MEMORIA_DEITADO` e `MEMORIA_PISOTEIO`, até uns 60 m da câmera. O desenho recebe `QuadroMundo::memoria`, reenviada à
    placa só nos blocos que mudaram. A grama (`world::grama`) só lê.
  - Teto: 2048 blocos (32.768 m²). Passando disso, sai primeiro o bloco mais perto de voltar ao normal. O teto por camada
    está no formato e ainda não é aplicado.
  - Vai no save e no hash; sem nada lembrado, não soma nada ao hash. A tabela de camadas vai junto: nome que a versão não
    conhece abre, continua se apagando e é gravado de novo. Camada de jogo ainda não se declara na cena nem por script.
  - **Só o chão**, por (x, z). Andares, pontes e paredes não são cobertos: quem passa na ponte não marca, e o que está
    embaixo dela não sabe disso. Entrariam com uma altura por bloco, isto é, mais de um bloco no mesmo canto.
  - Poderiam passar a usá-la depois, e hoje têm cada um o seu registro: pegadas e marcas na lama, rastros de pneu e de pé
    sujo (`superficie.rastro`), marcas de tiro e de sangue no chão e o molhado das poças rasas. A sujeira nos corpos não:
    fica no corpo, e não no lugar.
- `world::Tarefa`: trabalho fora do passo. O passo em que o resultado entra é marcado na hora do
  pedido, nunca "quando ficar pronto".
  Quem espera numa thread do rayon ajuda nos outros trabalhos dele até o resultado sair. Por isso: não
  espere uma `Tarefa` segurando uma trava que outro trabalho do rayon possa pedir, e não compartilhe a
  mesma `Tarefa` entre mundos. Nos dois casos, a espera pode nunca acabar.
- Projeto portátil: manifesto `projeto.evengia.ron`; caminhos relativos à pasta do projeto; pacote
  `*.evpack` (zip sem `.evengia/`, caches e temporários).

## 8. `api`

- gRPC local em `127.0.0.1:47960` (`EVENGIA_API`), em dois arquivos do pacote `evengia.v1`:
  `proto/evengia/v1/engine.proto` (`Engine`, `Simulation`, `Entities`, `Scene`, `Cameras`, `Game`,
  `Snapshots`, `Media`, `Events`, `Scripts`) e `gameplay.proto` (`Input`, `Audio`, `Ui`, `Physics`,
  `Animation`, `Gameplay`). `Input` e `Ui` dependem da janela, que preenche `api::PonteJogo`.
- **Chave:** cada `GrpcServer` sorteia uma chave de 256 bits e a exige em toda chamada, no metadado
  `evengia-chave`; sem ela, `UNAUTHENTICATED`. O host de scripts a recebe na primeira linha da entrada
  padrão (`--chave-stdin`), nunca na linha de comando nem em variável de ambiente. No editor, no runtime
  de desenvolvimento e no `evengia servidor`, endereço e chave ficam em `<projeto>/.evengia/api.json`
  (`{"endereco", "chave", "pid"}`; `api-<pid>.json` se outro já atende no projeto), apagado ao fechar e
  fora do alcance das ferramentas de arquivo do MCP. O jogo exportado não grava o arquivo nem
  abre porta: os scripts rodam no processo. Em Rust: `api::Acesso` e `api::ChaveApi` (interceptador do
  cliente). No SDK C#: `EngineClientOptions.Key` e `EngineKey.Find`.
- Memória compartilhada: arquivo mapeado em `<projeto>/.evengia/shm/particles.bin`, reescrito a
  cada passo depois do primeiro `OpenSharedMemory`.
  §8.2 Layout v1 (little-endian): cabeçalho de 64 bytes — `EVSM` (0), versão u32 (4), contador de
  escrita u64 (8; seqlock: ímpar = escrita em andamento, releia), passo u64 (16), quantidade u32
  (24), capacidade do arquivo u32 (28), sinais u32 (32; bit 0 = arquivo substituído por um maior no
  mesmo caminho: reabra), reservado u32 (36), tempo simulado f64 (40), reservado (48..64) —
  seguido de `count` × (x, y, z, temperatura) em f32 e `count` × u16 de material. O índice é o id
  da partícula no `Sim`; slot livre tem material `0xFFFF`.
- Autor das operações de cena: campo `author` do `ApplyOps`; nas chamadas sem esse campo, metadado
  gRPC `evengia-autor` (padrão `script`). Mudanças do mundo vivo sem operação de cena viajam como
  `InputEvent::Jogo` com os prefixos `api.`, `rigidos.` e `jogo.` e entram no replay.
- **Leitura sem travar**: `EngineHandle::quadro()` e `EngineHandle::painel()` (§15). `with`/`with_mut`
  ficam para edição.
- **Condições sem trava**: `EngineHandle::avaliar(expr)` responde pelo quadro publicado;
  `Resposta::Desconhecido` pede a avaliação na engine (`evaluate_bool`).
- **Captura e som**: `FrameCapture::capture_bgra` para captura contínua; `AudioTap` e
  `EngineHandle::ler_audio` para a mistura final (hoje só com `--audio-offline` no runtime).
- **Projetos**: `api::modelos_de_jogo()`, `api::criar_projeto(pasta, nome, modelo)`,
  `EngineHandle::abrir_projeto`. Os modelos são procurados em `EVENGIA_MODELOS`, em `templates/jogos/`
  ao lado ou acima do executável e no repositório.
- **Desfazer com arquivos**: `Engine::editar_arquivos` e `registrar_arquivos`; `iniciar_grupo` e
  `encerrar_grupo` juntam cena e arquivos num passo só.
- **Navegação** (extensão `nav`): ação `andar_ate` (params `destino` vec3 ou `alvo` entidade,
  `distancia`, `max_distancia`, `velocidade`, `seguir`, `perfil`, `parar`); eventos `nav.started`,
  `nav.arrived`, `nav.failed`, `nav.stopped` e `nav.unreachable` (segue alguém sem caminho até ele: continua
  tentando). Numa entidade com personagem ela escreve a ação `mover`.
  Longe do jogador, o campo é montado em segundo plano no trecho entre quem anda e o destino (até 256 m). O rio com
  `corrente` conta como água no rio inteiro, e a ponte que dorme como chão (gerador `construcao` com `montagem`
  `ponte`, ou a etiqueta `passagem` em qualquer entidade de partículas). Quem tem personagem e não acha caminho a pé
  procura a nado.
  A rota parte do piso em que a pessoa está (o mais alto até um degrau acima dos pés; na água, o fundo), e nunca do que a
  cobre: tabuleiro, andar de cima, marquise. O destino ainda se ajusta ao piso mais perto, até 2,5 m acima ou abaixo.
  As cabeceiras de uma ponte enterradas no terreno nascem presas a ele, como a fundação de uma casa. Limites: escavar em
  volta não as solta, e a ponte de pedra cortada só no meio pode ficar com as duas metades em balanço (cortada dos dois
  lados, o meio cai). Além de 256 m não há garantia de caminho: o grafo de regiões distantes usa os resumos dos níveis de
  detalhe pela coordenada deles, que só coincide com a da navegação quando as duas grades têm o mesmo lado (a dela, 32 m).
  Corpo dinâmico e veículo são da física: a navegação nunca grava a pose deles, nenhuma ação os vira
  (`olhar` num veículo é da câmera), e `andar_ate` sem regra de movimento responde `nav.failed` com
  `motivo` `movida_pela_fisica`. Para levar um carro, mande `acelerar` e `virar`.
- **ModBridge** (**alpha**): serve o Control API de `proto/modbridge/v1/control.proto` (cópia do
  repositório `modbridge`, protocolo 1.9) em `127.0.0.1:47910` (`EVENGIA_MODBRIDGE`). Capacidades e
  limites em [IA.md §13](IA.md#13-adaptador-nativo-do-modbridge).

### Ritmos

Três ritmos desacoplados:

1. **Simulação** — passo (`dt`) entre as predefinições **100 / 75 / 50 / 33 / 25 / 16 / 10 ms**;
   abaixo de 10 ms o passo é **livre** (contínuo, resolução 0,5 ms) até o piso técnico de
   **2 ms**; 100 ms é o teto (`world::ritmo`). Ritmo `EngineConfig::ritmo`: `Adaptativo` (padrão
   do Editor e do Runtime) ou `Fixo(dt)` (`Fixo(0)` = passo da cena, padrão do Headless e do
   treino). O governador (`api::RateGovernor`) mede o custo de parede de cada passo numa janela
   (120 passos) e escolhe o **menor** passo cujo p99 previsto ocupe até 80% do passo ÷
   velocidade (p99 60 ms → 75 ms); sobe na hora quando o p99 desde a última troca passa do passo
   ou passos são descartados; desce só depois de 3 s de folga (a espera dobra, até 48 s, quando
   uma descida é desfeita em menos de 10 s). Com folga sobrando, não desce de 1/60 s, a menos que a cena
   peça um passo menor, e reserva o tempo que o quadro usa na mesma placa
   (`EngineHandle::informar_quadro`). Toda troca é a entrada
   `InputEvent::Sistema { dt_ms }`, gravada no replay e no voltar no tempo; o passo vai no
   snapshot (`SimConfig`). Subpassos (`world::ritmo::substeps_for`): até o passo base da cena o
   subpasso `h` fica igual ao da base; acima dele `h` pode crescer linearmente até 2× no teto
   (troca de precisão documentada; corpos articulados recebem mais subpassos só para si, por `Sim::definir_subpassos`).
2. **Entradas e salvamento** — o quadro enfileira as entradas do jogador
   (`EngineHandle::queue_input` / `Engine::queue_input`, sem esperar o passo em andamento); elas
   são aplicadas e gravadas no começo do próximo passo (latência ≤ 1 passo). Salvamento
   automático (`EngineConfig::salvamento_automatico`): copia o estado no fim de um passo a cada
   intervalo e comprime/grava em `snapshots/<nome>_<k>.evsnap` (rodízio) numa thread própria.
3. **Quadros** — a tela desenha entre os dois últimos passos publicados (§15), com o `alpha` do
   próprio par, sem esperar o passo. O quadro fica até um passo atrás da simulação.

Métricas: `Engine::rhythm_metrics()` (passo, predefinição ou livre, subpassos, custo p50/p99,
carga, passos/s, latência média e máxima das entradas, trocas, salvamento) e os campos novos de
`SimMetrics` (10–18) e `SimState.step_dt_ms` (12) no gRPC.

## 9. `game`

- Regras em dados na seção `game` da cena: campos, efeitos, eventos e condições em
  [FORMATOS.md §5 e §6](FORMATOS.md#5-seção-de-jogo-game).
- Pedidos do jogador que passam pelas regras são eventos `jogo.*` (`jogo.atacar`, `jogo.recarregar`,
  `jogo.equipar`, `jogo.fabricar`, `jogo.comprar`, `jogo.vender`, `jogo.construir`, `jogo.usar_item`,
  `jogo.largar`...). `game::comando` devolve o resultado ou o motivo da recusa; na tela, a recusa é
  o evento `game.refused`.
- UI de jogo: `*.ui.ron`, recarga a quente.
- Controles: ações nomeadas, globais em `<projeto>/controles.ron`, extras por fase na cena; escolhas do
  jogador em `%APPDATA%/Evengia/<projeto>/controles.ron`.

## 10. `mcp`

- `.mcp.json` do modelo de projeto registra o servidor `evengia` (comando `evengia-mcp`, stdio, bin do
  crate `cli`). Ele conecta ao editor aberto pelo HTTP local (`127.0.0.1:47961`, anunciado em
  `<projeto>/.evengia/editor.json`) ou abre a engine em modo headless.
- Permissão por grupo (`permitir`, `confirmar`, `bloquear`), modo somente leitura e, só pelo usuário,
  modo autônomo. O que age fora da pasta do projeto pede confirmação sempre.
- Edições de cena e de arquivo entram no mesmo desfazer, com autor `claude`.
- `mcp::Catalogo` oferece as mesmas ferramentas em processo, com as mesmas permissões e histórico.
- Catálogo, permissões e segurança em [MCP.md](MCP.md).

## 11. IA de linguagem e geração (motor-llm)

- Contrato `proto/motorllm/v1/motorllm.proto` (protocolo 8). Endereço: pipe `\\.\pipe\motor-llm`
  (preferido) ou `127.0.0.1:47950`; variável `MOTORLLM_ENDERECO` (`pipe://nome` ou
  `tcp://host:porta`, só nesta máquina). Motor mais antigo: `ErroMotor::RecursoAusente`.
- Tudo opcional: sem o motor, a engine funciona e a construção assistida usa o planejador por regras.
- O motor roda aqui, mas o **modelo pode ser online**: cada resposta traz `Origem` e `Custo`.
- Modelo por função (`Funcao`: conversa, imagem, modelo 3D, voz, transcrição, música, efeitos) em
  `<projeto>/.evengia/ia-modelos.json`; `Escolha::Padrao` não envia modelo.
- `motor::Fiscal` autoriza toda conversa e geração. **Sem fiscal, o `Motor` recusa** o que não roda
  comprovadamente neste computador.
- `mcp::Consentimento` é o único livro de gastos do projeto (modo autônomo, teto em dólares e tokens,
  gasto e reservas), em `%APPDATA%/Evengia/ia/<blake3 do caminho>.ron`, fora da pasta do projeto.
  Geração reserva o custo antes; sem teto, nada pago passa. Conversa sem preço conhecido conta só
  tokens e exige limite deles; geração sem preço conhecido é recusada.
- Nenhuma ferramenta MCP muda o teto ou o modo autônomo, baixa modelo, aceita licença ou decide o uso
  online.

## 12. Portas e arquivos

| O quê | Endereço / caminho |
| --- | --- |
| API gRPC | `127.0.0.1:47960` (jogo exportado: porta livre), chave por execução em `<projeto>/.evengia/api.json` |
| MCP HTTP | `127.0.0.1:47961` |
| ModBridge Control API (adaptador) | `127.0.0.1:47910` |
| motor-llm | `\\.\pipe\motor-llm` ou `127.0.0.1:47950` |
| Canal de controle do jogo aberto | `127.0.0.1`, porta livre, chave por sessão em `EVENGIA_CONTROLE_CHAVE` |
| Blender | `127.0.0.1`, porta livre, chave por sessão |
| Estado do editor aberto | `<projeto>/.evengia/editor.json` |
| Caches, snapshots, replays, sessões do estúdio | `<projeto>/.evengia/` (fora do pacote) |
| Decisões do usuário sobre IA e gastos | `%APPDATA%/Evengia/ia/` |

A lista completa de arquivos está em [COMO-RODAR.md §7](COMO-RODAR.md#7-portas-e-arquivos).

## 13. `blender` e `exportar`

- **Blender** 5.0 ou mais novo, achado por `EVENGIA_BLENDER`, pelo caminho de Ferramentas
  externas do editor ou sozinho, nesta ordem. O add-on
  `tools/evengia-blender/` (GPL, processo separado; `EVENGIA_BLENDER_ADDON` troca a pasta) recebe JSON por linha. Operações
  e argumentos em `tools/evengia-blender/operacoes.json`. Móveis e construções saem por receita (`peca.montar`,
  `peca.mudar`, `peca.levar`; medidas em `receitas.json`, os dois arquivos feitos por `gerar_catalogo.py`): a ficha
  fica na propriedade `evengia_peca` do objeto, e o que mudou é medido na malha. `python.executar` só roda com o modo autônomo
  ou confirmação.
- **Exportar** (`exportar::exportar`): pasta com `<Nome>.exe`, `jogo.ron`, `dados.evpack`, `assets/`,
  `scripts/` (se houver C#, só a DLL compilada) e `LICENCAS.txt`. O jogo exportado não abre canal de
  controle nem ModBridge e só aceita `--janela`, `--qualidade`, `--placa` e `--sem-vsync`.
- **Procedência**: `<projeto>/assets/procedencia.ron`. Restrição ou licença desconhecida gera aviso ao
  gerar e ao exportar, sem bloquear.

## 14. Entidades híbridas

- `EntityKind::Modelo`, `Sprite` e `Emissor` (`world::scene::hibrido`;
  [FORMATOS.md §4.9](FORMATOS.md#49-modelos-sprites-e-emissores)). A extensão `rigidos` mantém o mundo
  rígido no mesmo `dt` do `Sim` e entra no snapshot, no replay e no hash. Emissor é só visual.
- **Acoplamento**: corpo com `particulas: true` vira colisor do `Sim`; o impulso das partículas volta
  ao corpo. Terreno, construções e partículas sólidas viram colisores rígidos, refeitos só onde mudaram.
- **Consultas** (`World` e `Engine`): `raio`, `varredura`, `sobreposicao`, `sobreposicao_caixa`,
  `no_chao`, `velocidade`. **Comandos** (entram no replay): `impulso`, `impulso_em`,
  `definir_velocidade`, `teleportar`, `tocar_animacao`, `parar_animacao`, `encaixar`, `desencaixar`,
  `definir_expressao`. De um quadro, enfileire `api::hibrido::comando_*` com `queue_input`.
- **Ações** de personagem: `mover`, `olhar`, `pular`, `correr`, `agachar`, `subir`; de veículo:
  `acelerar`, `virar`, `frear` ou `freio_mao`, `desvirar`.
- **Eventos**: `contato.inicio`, `contato.fim`, `sensor.entrou`, `sensor.saiu`, `animacao.fim`,
  `animacao.marca`, `personagem.pulou`, `personagem.pousou`, `personagem.pisou` (`pe`, `pos`, `rumo`,
  `velocidade`: som, pegada, respingo e animação saem dele), `veiculo.rodou`, `veiculo.desvirou`, `entity.lost`.
  `personagem.pisou` e `veiculo.rodou` (uma vez a cada 0,1 s por roda que anda em algo que se levanta: `roda`, `pos`,
  `normal`, `rumo`, `velocidade`, `derrapando`) dizem o chão: `material`, `solto` (é de partículas), `topo` (altura da
  superfície; na água, a dela) e `umidade`. `physics.splash` traz `velocidade` e `material`.
- **Respingos** (`render::combate`, opção `respingos`, ligada por padrão): gotas, lama, areia, poeira, lascas e faíscas saem desses eventos,
  de `contato.*`, de `combat.impact` e de `combat.toque` (golpe que encontra o cenário: `arma`, `ponto`,
  `normal`, `direcao`, `tipo`, `material`; não marca nem empurra), pelo `MaterialDef::tipo_do_respingo`. É só desenho; as partículas do chão
  continuam respingando sozinhas na simulação.
- Longe dos focos (`distancia_suspensao`, 45 m por padrão) e fora das regiões ativas, o corpo fica suspenso; a etiqueta ou
  propriedade viva `sempre_ativo` o mantém.

## 15. Quadro publicado

Ao fim de cada passo a simulação publica um `Arc<QuadroMundo>` (`world::quadro`).
`EngineHandle::quadro() -> QuadroPar` devolve o último e o anterior sem esperar a trava.

- Pegue o par **uma vez por quadro** e use o mesmo `par.alpha()` na câmera, na extração e na interface.
- Por passo: partículas, estado das entidades, modelos, sprites, emissores, luzes, matrizes, clima,
  relógio e sons. Em `Versao<T>`, compartilhado e com número de revisão: materiais, terreno, entidades,
  grupos, conteúdo fora do `Sim`.
- `par.atual.jogo::<api::QuadroJogo>()` traz o que a interface do jogo mostra.
- `posicoes_gpu` só vem quando as posições da placa são exatamente as do quadro.
- Extensões completam o quadro em `WorldExtension::publicar`. Nada dele volta para a simulação.
- `EngineHandle::painel() -> Arc<Painel>`: cena autoral, histórico, métricas e scripts, para o editor.

## 16. Render

- `render::extract_quadro(&QuadroPar, &ExtractOptions, &mut ExtractCache) -> RenderScene`.
  `extract_scene(&World)` é atalho para ferramentas sem janela.
- Chamas: `ParticulasQuadro::chamas` traz quem arde e o calor que solta (W), medido pelo combustível gasto desde o
  quadro anterior. `ExtractOptions::chamas` (`ModoChamas`: desligadas, simples ou completas) liga o desenho:
  `render::extract::chamas` junta os focos vizinhos em até 24 volumes (`RenderScene::chamas`) e acrescenta até 8
  luzes. Os fogos próximos têm o ar em volta resolvido na placa (`ar_do_fogo`), numa grade para cada um, só para os
  mais importantes (`flame_air`), e a troca com a forma parada é gradual. Placa lenta, pelo tempo que o próprio ar
  leva nela, usa menos passos. É só desenho: nada volta para a simulação.
- Placa: a mais potente, ou a que contém o nome dado (`EVENGIA_PLACA`, `--placa`, opções do jogador).
- Qualidades `baixa`, `media` (padrão), `alta`, `ultra` e `auto` (começa em `alta` e ajusta a escala de
  resolução). Os nomes antigos (`baixo`, `medio`, `alto`) são aceitos.
- Meta: 1920×1080, 99% dos quadros em até 16,7 ms; `alta` na RTX 3080 Ti e `media` na GTX 1660 Super.
  Resultado: a medir (fase 11).

## 17. Estúdio e teste automático

- `estudio::Estudio`: o agente do chat do editor. Usa o `mcp::Catalogo` em processo; registra cada
  sessão em `<projeto>/.evengia/estudio/<id>/`.
- **Critério de pronto**: medido pela engine, não declarado pelo modelo ([IA.md §10](IA.md)).
- Dois formatos de teste jogado: `testes/*.partida.ron` (intenções; `evengia playtest --gravadas`,
  `exemplos-verif`) e `testes/*.roteiro.json` (entradas reais na janela; `jogo_roteiro` e o estúdio).

## 18. Versões de formato

| Versão atual | Formatos |
| --- | --- |
| 1 | manifesto, material, composto, regras, corpo, gerador, UI, controles, música, `*.visual.ron`, procedência, partida, pacote, contêiner do snapshot, memória compartilhada |
| 2 | cena e prefab, replay, `ParticleAsset` |
| 4 | simulação (`SIM_FORMAT_VERSION`; abre desde a 2) |
| 3 | modelo em cache (`visual::VERSAO_FORMATO`) |

Cenas e prefabs antigos são migrados na leitura. Snapshots de outra versão da simulação e replays do
formato 1 **não** abrem: o erro diz a versão, e o arquivo é preservado. Tabela completa em
[FORMATOS.md §2](FORMATOS.md#2-versões).
