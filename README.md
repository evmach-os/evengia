# Evengia

Engine de jogos de código disponível, escrita em Rust, em que **o mundo é uma simulação e o jogo é uma camada
em cima dela**. Materiais, corpos, água, fogo e clima seguem as próprias regras, e o que acontece no jogo
nasce daí.

*In English: a source-available game engine written in Rust, where the world is a simulation of materials, bodies and weather, and
the game is a layer on top of it. Free up to US$ 200,000 of gross revenue per year, then 3% of the amount above that. In beta; the
docs are in Brazilian Portuguese.*

## Objetivo

Numa engine comum, o cenário é imóvel e cada reação é programada à parte. A Evengia parte do contrário:

- **Um mundo que reage sozinho.** Fogo se espalha com o vento, chuva vira lama, parede racha onde bateu, sem
  efeito escrito caso a caso.
- **Jogos completos.** Personagens, veículos, objetivos, diálogos, interface, som e exportação prontos para
  usar, em 2D e 3D.
- **Criação ao alcance de mais gente.** Um projeto é uma pasta de textos legíveis, que se edita no editor, por
  script ou com a ajuda de uma IA pelo servidor MCP.
- **PC comum.** A meta é 1080p a 60 fps: 99% dos quadros em até 16,7 ms, numa RTX 3080 Ti em qualidade alta e
  numa GTX 1660 Super em qualidade média.
- **Uso justo.** Livre para aprender, criar, modificar e revender; só paga quem fatura alto
  ([licença](#licença)).

O mundo é híbrido: partículas para o que escoa, queima e quebra; modelos com malha e física rígida para
personagens, veículos e objetos. O solver XPBD roda na CPU e na GPU (wgpu).

> **Estado: beta, em desenvolvimento.** Os modelos e a maior parte dos exemplos já são jogáveis, mas a
> meta de desempenho ainda não foi provada em todas as cenas, e formatos e interfaces podem mudar. A locomoção por músculos e o
> adaptador do ModBridge são **alpha**; o chat que cria jogos é experimental. Ray tracing e DLSS estão
> projetados, ainda não implementados.

Uma árvore é feita de partículas de casca, cerne e folha; um corpo tem ossos, músculos de Hill e
carne; a chuva encharca a terra, que vira lama; a madeira pega fogo, vira brasa e solta fumaça que
o vento leva. As regras do jogo — gatilhos, objetivos, diálogos, roteiros, música, UI — leem e
mudam esse mundo pela mesma API que a IA, os scripts e o Claude usam.

## Recursos

- **Simulação**: partículas e restrições com solver XPBD (Gauss-Seidel por cores, o mesmo
  algoritmo na CPU de referência e na GPU com wgpu/WGSL), líquidos (PBF), sólidos rígidos e
  quebráveis (shape matching), granulares, calor e umidade; determinística (mesmo seed, mesmo
  resultado bit a bit; hash do estado para comparar execuções).
- **Materiais** em RON com transições (fusão, ebulição, combustão, lama, encharcar, apagar),
  compostos em camadas e recarga a quente. Fogo em vegetação pelas regras: a chama irradia e a
  coluna de gases quentes deita com o vento, pré-aquecendo o capim à frente e secando a copa das
  árvores vivas (a seiva repõe a água de folhas e casca).
- **Construções** de peças reais (tijolos, blocos, tábuas, vigas, telhas, toras) unidas por
  **ligantes** (argamassa, cimento, cola, barro, prego, parafuso, cavilha, corda) que racham com
  impacto e soltam com fogo, queima da madeira e umidade: casas, pontes, paredes, telhados,
  chaminés, cercas, barracas e tendas pelo gerador `construcao`.
- **Modelos, sprites e emissores**: malha com PBR, pele, animação e expressões; corpos rígidos, juntas,
  personagem (andar, pular, nadar, agachar) e veículo, trocando força com água, areia e construções.
- **Corpos** simulados com músculos de Hill, carne que preenche a pele (malha base do MakeHuman,
  CC0, nos humanos), ligamentos, equilíbrio, animação como alvo dos músculos, expressões faciais e
  sensores; gerador de corpos (humanos, quadrúpedes, criaturas). Servem a pesquisa e treino, não a
  personagem de jogo; a marcha treinada por músculos está em alpha
  ([docs/IA-LOCOMOCAO.md](docs/IA-LOCOMOCAO.md)).
- **Geradores e importação**: terreno, árvores, rochas, água (lagos e rios), formas SDF; GLB, glTF, FBX, OBJ e
  `.blend` como modelo ou como partículas, edição no Blender com volta ao projeto, personagens do MPFB (`.mhm`) e músculos do OpenSim (`.osim`), com cache.
- **Clima** (nuvens, chuva, vento, nascentes, temperatura por hora e estação), **níveis de
  detalhe** (ativo, reduzido, agregado, em disco) com streaming de regiões por orçamento,
  entidades longe adormecidas até o foco chegar perto (`configuracoes.lod` do projeto) e **eras**
  (anos acelerados com o mundo agregado, linha do tempo de snapshots).
- **Camada de jogo** declarativa: gatilhos, spawns, checkpoints, objetivos com dependências,
  vitória e derrota, roteiros, máquinas de estados, interações, diálogos, inventário, música por
  regra, combate, inimigos, sobrevivência, corrida, sensores de partículas, linguagem de condições sobre o
  jogo e a simulação; análise estática da fase. Cinco **modelos de jogo** prontos para estender.
- **Interface do jogo** em `*.ui.ron` (menus, HUD, pausa, opções, inventário, diálogo), **áudio**
  (sons físicos sintetizados, música dinâmica, falas com visemas, mixer) e **controles** por ações
  nomeadas com remapeamento.
- **Scripts** em C# (.NET 10, Roslyn), Lua ou TypeScript, uma linguagem por projeto, com recarga a quente, dentro do
  processo do jogo.
- **IA de criação** pelo Motor LLM (opcional): agente que monta o jogo inteiro pelo chat do editor e gera
  imagem, 3D, voz, música e efeitos, com modelo por função, teto de gasto por projeto e registro de
  licenças.
- **IA de corpos e fases**: neuroevolução, políticas ONNX executadas dentro da engine, ambiente Gym em
  Python, teste automático de fases, eras com genoma e cultura; adaptador nativo do ModBridge.
- **Editor** com compositor, play/pausa/quadro a quadro/voltar no tempo e desfazer com autor;
  **runtime** sem editor; **CLI** (`evengia`); servidor **MCP** para o Claude Code.
- **Exportação** do jogo para Windows: executável com nome e ícone próprios, dados e licenças, sem o
  editor.
- **Ritmos** da simulação (passo adaptativo de 100 a 2 ms ou fixo, com interpolação na tela).
- **Projeto portátil**: uma pasta com tudo em texto versionável, empacotável em `.evpack`; e a
  engine portátil (`evengia dist --portatil`), com atalhos `.cmd` e `LEIA-ME-PORTATIL.md`, para
  rodar noutra máquina sem instalar nada.

## Requisitos

- Windows 11 (desenvolvimento e testes); GPU com suporte a wgpu (Direct3D 12 ou Vulkan) para o
  editor, o runtime e o solver na GPU. Sem ela, a simulação sem janela roda na CPU.
- Rust 1.95 ou mais novo (edição 2024) — [rustup](https://rustup.rs).
- .NET SDK 10 (`scripting/global.json`) para os scripts C#.
- Opcionais: [Motor LLM](https://github.com/evmach-os/motor-llm) (chat e geração), Blender 5.0+ (FBX, OBJ, `.blend` e modelagem), MPFB e OpenSim
  (corpos simulados), Python 3.9+ (ambiente Gym), Claude Code (edição assistida).

## Compilar

```
cargo build --workspace --release
dotnet build scripting/Evengia.Scripting.sln -c Release
```

Binários: `evengia` (CLI), `evengia-editor`, `evengia-runtime`, `evengia-mcp` (em
`target/release/`) e `evengia-scripthost` (em `scripting/src/Evengia.ScriptHost/bin/`). Detalhes,
validação, variáveis de ambiente e portas em [docs/COMO-RODAR.md](docs/COMO-RODAR.md).

## Início rápido

```
# um projeto novo a partir do modelo
evengia novo meu_jogo --nome "Meu jogo"
evengia-editor --projeto meu_jogo

# exportar para o jogador
evengia exportar meu_jogo --nome "Meu jogo"

# os projetos de exemplo e os modelos de jogo
evengia-runtime --projeto templates/jogos/corrida
evengia-runtime --projeto exemplos/fase-2d
evengia-editor --projeto exemplos/fase-3d
evengia validar exemplos/vale-v1

# verificar todos os exemplos sem janela (valida e joga cada um)
cargo run -p exemplos-verif --release --example verificar_projetos

# a simulação sozinha, com os exemplos executáveis de cada crate
cargo run -p sim-core --release --example cenas_referencia
cargo run -p game --example fase_2d
```

Para criar um jogo pelo chat, por um modelo ou à mão: [docs/GUIA.md §23](docs/GUIA.md#23-criar-um-jogo).

Com o Claude Code: abra a pasta do projeto; o `.mcp.json` registra o servidor `evengia` e o
`CLAUDE.md` explica as regras do projeto ([docs/MCP.md](docs/MCP.md)).

## Projetos de exemplo

| Projeto | O que demonstra |
| --- | --- |
| [exemplos/fase-2d](exemplos/fase-2d) | Fase 2D completa: plataformas, água funda, lava, fogo, NPC com diálogo e falas, objetivos, vitória/derrota, checkpoint, roteiro, música, UI, ação extra e script C# |
| [exemplos/fase-3d](exemplos/fase-3d) | Fase 3D completa: terreno, árvores, córrego, chuva, jogador e companheira híbridos, diálogo, roteiro, save, três câmeras na mesma cena |
| [exemplos/vale-v1](exemplos/vale-v1) | Terreno, árvores, rio, chuva, vento e fogo interagindo sem nada programado |
| [exemplos/criatura](exemplos/criatura) | Criatura com política treinada na terra que vira lama com a chuva (locomoção treinada em alpha) |
| [exemplos/mundo-aberto](exemplos/mundo-aberto) | 16 km² do gerador de mundo com streaming de regiões e população |
| [exemplos/eras](exemplos/eras) | Mundo acelerado por 100 anos, reaberto em três pontos da linha do tempo |
| [exemplos/humano](exemplos/humano) | Humano do MPFB com músculos do OpenSim e controlador treinado (locomoção em alpha; critério pendente) |

Modelos de jogo em `templates/jogos/`: `acao-primeira-pessoa`, `acao-terceira-pessoa`,
`aventura-sobrevivencia`, `corrida` e `quebra-cabeca-particulas`.

## Estrutura

| Pasta | Conteúdo |
| --- | --- |
| `crates/sim-core` | partículas, restrições, solver XPBD (CPU e GPU), passo, determinismo |
| `crates/materials` | materiais, transições, compostos, recarga a quente |
| `crates/sim-lod` | níveis de detalhe, regiões, agregação, streaming |
| `crates/nav` | navegação por regiões, caminhos 2D/3D, rotas no agregado |
| `crates/bodies` | esqueleto, músculos, carne, equilíbrio, marcha, animação, sensores |
| `crates/generators` | SDF, terreno, árvores, rochas, gerador de mundo |
| `crates/visual` | dados de modelo: malha, material, esqueleto, clipe |
| `crates/rigid` | física rígida, personagem e veículo |
| `crates/import`, `crates/blender` | modelos, `.mhm`, `.osim`, voxelização, caches; ligação com o Blender |
| `crates/world` | cena autoral, quadro publicado, prefabs, snapshot, replay, clima, eras, projeto |
| `crates/game` | regras da fase: objetivos, combate, sobrevivência, corrida, diálogo, controles |
| `crates/ui` | interface do jogo (`*.ui.ron`) |
| `crates/render` | render wgpu (só lê o quadro publicado) |
| `crates/audio` | sons, música dinâmica, falas, mixer (só lê o quadro publicado) |
| `crates/api` | `Engine` em processo, gRPC local, memória compartilhada, navegação |
| `crates/mcp` | servidor MCP para o Claude Code |
| `crates/motor`, `crates/estudio` | cliente do Motor LLM; agente que cria jogos |
| `crates/exportar` | exportação para Windows, procedência e licenças |
| `crates/agents`, `crates/agents-py` | IA, neuroevolução, ONNX, ambiente Gym |
| `crates/editor`, `crates/runtime`, `crates/cli` | os programas |
| `crates/exemplos-verif` | verificação dos projetos de exemplo, síntese das falas, gerador do mundo aberto |
| `scripting/` | host de scripts C# e SDK |
| `proto/` | contratos gRPC (engine, ModBridge, Motor LLM, ONNX) |
| `assets/` | biblioteca padrão de materiais, regras, áudio sintetizado e amostras |
| `templates/projeto/`, `templates/jogos/` | projeto básico e modelos de jogo |
| `tools/` | add-on do Blender (GPL, processo separado), portátil, checagem |
| `exemplos/` | projetos de exemplo |
| `docs/` | documentação |

## Documentação

- [docs/GUIA.md](docs/GUIA.md) — guia do usuário: criar, importar, exportar, gastos e licenças, editor, cenas, materiais, corpos,
  clima, regras de jogo, UI, áudio, controles, scripts, salvamento, IA, mundo aberto, MCP.
- [docs/FORMATOS.md](docs/FORMATOS.md) — referência de todos os formatos de arquivo, com exemplos.
- [docs/COMO-RODAR.md](docs/COMO-RODAR.md) — compilar, rodar cada programa, variáveis de ambiente,
  portas, solução de problemas.
- [docs/ARQUITETURA.md](docs/ARQUITETURA.md) — módulos, dependências, um passo de ponta a ponta,
  determinismo, threads, níveis de detalhe.
- [docs/MCP.md](docs/MCP.md) — servidor MCP: ferramentas por grupo, permissões, segurança.
- [docs/IA.md](docs/IA.md) — Motor LLM, estúdio, agentes, Gym, neuroevolução, ONNX, ModBridge.
- [docs/CONTRACTS.md](docs/CONTRACTS.md) — contratos entre módulos (nomes, formatos, portas). Por assunto:
  [scripts](docs/CONTRATO-SCRIPTS.md), [amassados e sujeira](docs/CONTRATO-SUPERFICIES.md),
  [prioridades da simulação](docs/CONTRATO-PRIORIDADES.md) e [ray tracing e DLSS](docs/CONTRATO-RAIOS-E-DLSS.md).
- [docs/VERSOES.md](docs/VERSOES.md) — como uma versão é lançada.

Texto de interface, logs, comentários e documentação em português do Brasil.

## Licença

Código disponível, com licença própria da Evmach Tecnologia Ltda. **Você pode criar e vender jogos, modificar a engine e
revendê-la, com código aberto ou fechado.** É gratuito sem fins comerciais, em uso interno e até US$ 200 mil de receita bruta por
ano; acima disso, 3% do que passar do limite (1,5% com a versão de um revendedor regular). Texto em [LICENCA.md](LICENCA.md);
contribuições em [CONTRIBUTING.md](CONTRIBUTING.md) e [CLA.md](CLA.md).

Contato: <contato@evmach.com.br>. EvMach é a marca da Evmach Tecnologia Ltda.
