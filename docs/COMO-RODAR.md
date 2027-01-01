# Evengia — Como compilar e rodar

Guia prático: requisitos, compilação (Rust e C#), validação, executáveis, servidores, variáveis de
ambiente, portas e arquivos, exemplos por crate e solução de problemas. Tudo conferido no código;
a arquitetura está em [`ARQUITETURA.md`](ARQUITETURA.md) e os contratos em
[`CONTRACTS.md`](CONTRACTS.md).

> Estado do código: os binários `evengia` e `evengia-mcp` (crate `cli`), `evengia-editor` e
> `evengia-runtime` existem; as linhas de comando abaixo foram conferidas no código. O `evengia`
> e o `evengia-mcp` tiveram uma verificação ponta a ponta com o Claude Code real, na versão 1. O que ainda não está
> completo vem marcado como **alpha** (existe, em estágio inicial), **beta** (funciona, em
> refinamento) ou **pendente** (ainda não existe), com o que falta. Os exemplos
> (`cargo run -p <crate> --example <nome>`) continuam rodando sem os binários.
>
> A versão 2 ainda não foi executada nem medida: a verificação citada acima é da versão 1, e os números
> novos estão a medir (fase 11).

## Sumário

1. [Requisitos](#1-requisitos)
2. [Compilar](#2-compilar)
3. [Validar uma mudança](#3-validar-uma-mudança)
4. [Projetos](#4-projetos)
5. [Executáveis e servidores](#5-executáveis-e-servidores)
6. [Variáveis de ambiente](#6-variáveis-de-ambiente)
7. [Portas e arquivos](#7-portas-e-arquivos)
8. [Exemplos executáveis por crate](#8-exemplos-executáveis-por-crate)
9. [Solução de problemas](#9-solução-de-problemas)

---

## 1. Requisitos

| O quê | Versão / detalhe | Onde está fixado |
| --- | --- | --- |
| Windows 11 | Plataforma alvo (caminhos `%APPDATA%`, named pipe do motor-llm, registro do Windows na detecção de ferramentas do editor) | — |
| Rust | `rust-version = "1.95"` (mínima), `edition = "2024"`; o ambiente atual usa 1.99 | `Cargo.toml` da raiz (`[workspace.package]`) |
| rustfmt | `edition = "2024"`, `max_width = 100` | `rustfmt.toml` |
| .NET SDK | `10.0.100` com `rollForward: latestFeature`; projetos em `net10.0` | `scripting/global.json`, `scripting/Directory.Build.props` |
| GPU | Adaptador compatível com `wgpu` 30 (no Windows, DX12 ou Vulkan) para render, solver GPU e inferência em lote. Sem GPU a simulação na CPU funciona; o render e o solver GPU devolvem erro (ver [§9](#9-solução-de-problemas)) | `[workspace.dependencies]` (`wgpu`) |
| Python (opcional) | ≥ 3.9 (PyO3 com `abi3-py39`), só para o módulo `evengia_gym` (`crates/agents-py`); `gymnasium` opcional | `[workspace.dependencies]` (`pyo3`) |
| `protoc` | Não precisa instalar: `protoc-bin-vendored` é usado nos `build.rs` de `api`, `agents` e `motor` | `[workspace.dependencies]` |
| Ferramentas externas (opcionais) | Blender, MPFB, OpenSim e Claude Code são detectados pelo editor; nenhuma é obrigatória | `crates/editor/src/ferramentas/deteccao.rs` |
| Blender (opcional) | 5.0 ou mais novo, para importar FBX, OBJ e `.blend` e para a IA modelar | `blender::instalacao::VERSAO_MINIMA` |
| motor-llm (opcional) | conversa, imagem, 3D, voz, música e efeitos; protocolo 8 para todos os recursos. Sem ele a engine funciona | CONTRACTS §11 |

## 2. Compilar

### 2.1 Rust

```powershell
cargo build --workspace                 # perfil dev
cargo build --workspace --all-targets   # inclui exemplos (é o que a validação pede)
cargo build --workspace --release       # perfil release
cargo build -p api                      # um crate só
```

Perfis (`Cargo.toml` da raiz):

| Perfil | Configuração |
| --- | --- |
| `dev` | `opt-level = 1`, `debug = "line-tables-only"`; todas as dependências externas com `opt-level = 2` (`[profile.dev.package."*"]`: física, gRPC e wgpu rápidos mesmo em debug) |
| `release` | `opt-level = 3`, `lto = false`, `codegen-units = 16`, `debug = "line-tables-only"`, `strip = "debuginfo"`, `incremental = true` |
| `bench` | herda de `release` |

Features:

| Crate | Feature | Padrão | O que liga |
| --- | --- | --- | --- |
| `sim-core` | `gpu` | não (`world`, `api`, `render` e `cli` a ligam) | solver na GPU |
| `agents` | `gpu`, `llm`, `construcao` | sim | inferência na GPU; cliente do motor-llm; teste de fases e construção assistida |
| `mcp`, `cli` | `ia` | sim | ferramentas `ia_*` e `experimento_*` |
| `runtime` | `jogo` | sim | o executável; sem ela fica só a biblioteca do canal de controle |
| `motor` | `simulado` | não | motor-llm simulado, para testes |

Onde ficam os binários (diretório alvo padrão `target/`; com `CARGO_TARGET_DIR`, nele):

| Binário | Crate | Caminho (dev / release) |
| --- | --- | --- |
| `evengia.exe` | `cli` | `target\debug\` / `target\release\` |
| `evengia-mcp.exe` | `cli` (`src/bin/evengia-mcp.rs`) | idem |
| `evengia-editor.exe` | `editor` | idem |
| `evengia-runtime.exe` | `runtime` | idem |
| `evengia_gym.dll` (módulo Python) | `agents-py` (`cdylib`) | idem — renomeie para `evengia_gym.pyd` |
| exemplos | qualquer crate | `target\<perfil>\examples\` |

### 2.2 C# (`scripting/`)

```powershell
dotnet build scripting/Evengia.Scripting.sln               # Debug
dotnet build scripting/Evengia.Scripting.sln -warnaserror  # como a validação pede
dotnet build scripting/Evengia.Scripting.sln -c Release
```

Saída do host: `scripting\src\Evengia.ScriptHost\bin\<Debug|Release>\net10.0\evengia-scripthost.exe`
(e `.dll`). A engine procura exatamente essa pasta (a compilação mais recente) quando
`EVENGIA_SCRIPTHOST` não está definida. Propriedades comuns (`Directory.Build.props`):
`TreatWarningsAsErrors`, `Nullable`, `Deterministic`, mensagens do compilador em pt-BR. Versões de
pacotes centralizadas em `Directory.Packages.props` (Grpc.Net.Client, Google.Protobuf,
Grpc.Tools, Grpc.AspNetCore.Server, Microsoft.CodeAnalysis.CSharp). O cliente gRPC C# é gerado de
`proto/evengia/v1/engine.proto` e `gameplay.proto` no build de `Evengia.Protocol`.

### 2.3 Python (`agents-py`, opcional)

```powershell
cargo build -p agents-py --release
copy target\release\evengia_gym.dll <pasta>\evengia_gym.pyd
python crates\agents-py\python\exemplo_gym.py <pasta>
```

`exemplo_gym.py` procura o `.pyd` na pasta do argumento, senão em `EVENGIA_GYM_PASTA`, senão em
`target/a-ai/python` (relativo à raiz do repositório).

## 3. Validar uma mudança

No dia a dia, só os crates que mudaram (regra 6 do [AGENTS.md](../AGENTS.md)). Tudo, como a CI faz:

```powershell
cargo build --workspace --all-targets
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
dotnet build scripting/Evengia.Scripting.sln -warnaserror
dotnet format scripting/Evengia.Scripting.sln --verify-no-changes
```

Lints do workspace (`[workspace.lints]`): `clippy::all` em `warn` (vira erro com `-D warnings`),
com `too_many_arguments`, `type_complexity`, `new_without_default`, `large_enum_variant` e
`module_inception` liberados; `unsafe_op_in_unsafe_fn` negado.

Testes (Fase 10): `cargo test --workspace` roda os unitários e os de aceite (água contra o
rompimento de barragem de Martin & Moyce, reologia do solo por umidade, determinismo do passo
com 1 e 4 threads, biblioteca de materiais limpa, superfície dos líquidos por blocos, calibração
dos músculos do OpenSim, gravador de desempenho). Os de aceite do solver ficam em
`crates/sim-core/tests/aceite.rs`; para rodar só eles: `cargo test -p sim-core --test aceite`.

O contrato também pede o validador de esquema dos arquivos:

```powershell
cargo run -p cli -- validar <projetos, pastas ou arquivos> [--scripts] [--json] [--estrito]
cargo run -p cli -- validar assets exemplos templates/jogos   # o que a CI roda
```

Diagnósticos `arquivo:linha:coluna`; sai com 1 se houver erro (com `--estrito`, também com
aviso); `--scripts` compila os C# com `evengia-scripthost --check`. Só os scripts C# de uma pasta:
`evengia-scripthost --check` (ver [§5.6](#56-host-de-scripts-c-evengia-scripthost)).

O nome do subcomando é `validar`; `validate` é apelido declarado no `clap`
(`#[command(alias = "validate")]` em `crates/cli/src/main.rs`), e as duas formas fazem o mesmo.

## 4. Projetos

Um projeto é uma pasta com `projeto.evengia.ron` (manifesto) — modelo em `templates/projeto/`,
embutido no binário por `world::project::template`; os cinco modelos de jogo ficam em `templates/jogos/`
e são lidos do disco (`EVENGIA_MODELOS`, ou ao lado ou acima do executável). Todos os caminhos são relativos à pasta do
projeto; `world::ProjectPaths::resolve` recusa `..` que sobe, caminhos absolutos fora, unidades e
links que levam para fora. Pastas do modelo: `cenas/`, `materiais/`, `prefabs/`, `regras/`,
`scripts/`, `ui/`, `assets/`, `audio/`, mais `.mcp.json`, `CLAUDE.md` e `.gitignore`. Cena
inicial do modelo: `cenas/inicial.scene.ron` (há também `inicial_2d`, `criatura_lama` e
`mundo_completo`).

`<projeto>/.evengia/` guarda o que a engine gera (caches, snapshots, replays, eras, memória
compartilhada, regiões em disco, anúncio do editor, permissões e histórico do MCP, sessões do estúdio,
escolha de modelos de IA, jogos exportados). Fica fora do
pacote `.evpack`. `world::Project::open` recria `.evengia/{cache,eras,snapshots,replays,shm}` e
`cache/indice.ron` a cada abertura.

Projetos de exemplo completos (abrem, validam e rodam) ficam em `exemplos/`: `fase-2d`, `fase-3d`,
`vale-v1`, `criatura`, `mundo-aberto`, `eras` e `humano` (o que cada um demonstra está no
[GUIA.md §22](GUIA.md#22-os-projetos-de-exemplo)). Para conferir todos sem janela, inclusive os modelos de jogo:
`cargo run -p exemplos-verif --release --example verificar_projetos` (copia cada projeto para
`<CARGO_TARGET_DIR>/exemplos-verif/<nome>`, valida todos os arquivos e joga ou mede cada um; limite
a CPU com `RAYON_NUM_THREADS` se a máquina estiver ocupada).

Criar um projeto: `evengia novo <pasta>` ([§5.3](#53-cli-evengia)); por código,
`world::Project::create(pasta, nome)` (é o que os exemplos da `api` fazem numa pasta
temporária); demonstração: `cargo run -p world --example projeto`.

## 5. Executáveis e servidores

### 5.1 Editor (`evengia-editor`)

```powershell
cargo run -p editor --release -- [--projeto <pasta>] [--cena C] [--roteiro R.ron] [--saida PASTA] [--frames N]
```

Flags (`crates/editor/src/main.rs`, `Args`):

| Flag | Efeito |
| --- | --- |
| `--projeto <PASTA>` | Pasta do projeto a abrir (opcional: sem ela, o editor abre sem projeto e o projeto é criado ou aberto pelas janelas "Novo projeto" e "Abrir projeto") |
| `--cena <CENA>` | Cena, relativa ao projeto (padrão: a inicial do manifesto) |
| `--roteiro <R.ron>` | Roteiro de automação (sequência de comandos sem humano; caminhos aceitam `{temp}`, `{roteiro}`, `{saida}`) |
| `--saida <PASTA>` | Pasta de saída dos prints do roteiro |
| `--frames <N>` | Fecha sozinho depois de N quadros |
| `--sem-grpc` | Não sobe a API gRPC (nem o host de scripts) |
| `--sem-scripts` | Não sobe o host de scripts C# |
| `--sem-mcp` | Não sobe o servidor MCP HTTP |
| `--porta-mcp <PORTA>` | Porta do MCP HTTP (padrão 47961) |
| `--modbridge [ENDEREÇO]` | Sobe o adaptador do ModBridge (só loopback; sem endereço: `EVENGIA_MODBRIDGE` ou `127.0.0.1:47910`). Também sobe com `EVENGIA_MODBRIDGE` definida ou `configuracoes.modbridge` no projeto ([§5.7](#57-modbridge-adaptador-nativo)) |
| `--sem-assistente` | Não abre sozinho o assistente de ferramentas externas |
| `--janela <LxA>` | Tamanho inicial (padrão `1600x960`) |

A sessão (`crates/editor/src/sessao.rs`) abre a engine em modo `Editor` (começa pausada, voltar
no tempo ligado, recarga a quente de materiais e assets), a API gRPC (`ServerConfig::from_env`:
`EVENGIA_API` ou `127.0.0.1:47960`; se não subir, segue sem scripts e avisa), o host de scripts
C# e o servidor MCP HTTP embutido (`127.0.0.1:<porta-mcp>`, anunciado em
`<projeto>/.evengia/editor.json`), com o estúdio do chat por cima dele. Tudo que o editor muda passa pela
`api` com autor `user`. A
tela "Ferramentas externas" detecta Blender, MPFB, OpenSim e Claude Code e registra o MCP com
`claude mcp add --scope user evengia -- <evengia-mcp> --projeto <projeto>`; o estado fica em
`%APPDATA%\Evengia\ferramentas.ron`. Logs: `api::init_tracing` (`RUST_LOG`, padrão `info`).
Corpos com controlador `ia:<arquivo.onnx>` andam pelas políticas (a extensão `politicas` do
`agents` é instalada no editor, no runtime, no `evengia rodar`/`servidor` e no `evengia-mcp`); o
log e as notas da abertura mostram `políticas ONNX: ...`.

Não há flag de placa: vale `EVENGIA_PLACA` ou a mais potente. O que dá para fazer no editor (chat, jogar
no viewport e em janela, Blender, exportar) está no [GUIA.md](GUIA.md#3-editor-e-compositor).

**Desempenho do editor.** A barra de status mostra `quadro X ms · render · extração` (passe o
mouse para o detalhe por etapa). Para gravar um período de uso: **Ver → Gravar desempenho** (ou
`Ctrl+Shift+F12`), use o editor normalmente e pare pelo mesmo menu, pelo botão "parar e exportar"
da barra de status ou pelo atalho. Saem em `<projeto>/.evengia/desempenho/`:

- `desempenho-<data>.csv`: um quadro por linha (separador `;`, vírgula decimal: abre direto no
  Excel/LibreOffice) com CPU da interface, intervalo entre quadros, espera pelo lock da
  simulação, extração por etapa (pele, peças/árvores, grupos, sólidos e folhas, fora da área
  ativa), render na CPU e superfície dos líquidos, tempo de GPU (carimbos de tempo, quando a placa
  tem), uso de CPU do processo e do sistema, custo do passo da simulação (p50/p99), passos/s,
  subpassos, partículas e triângulos;
- `desempenho-<data>.md`: resumo com média/p50/p95/p99/máximo de cada medida, onde vai o tempo do
  quadro, se a placa espera a CPU ou o contrário, e os 10 piores quadros.

Enquanto grava, o editor redesenha sem parar (parado, ele só redesenha a cada 250 ms). Em
roteiros: passos `IniciarDesempenho` e `PararDesempenho` (exemplo em
`crates/editor/roteiros/desempenho.ron`). `EVENGIA_PERFIL=1` também manda o detalhe do quadro
para o log a cada 60 quadros. Sem janela: `cargo run -p render --release --example perfil_quadro
-- [projeto] --quadros N --passos N` mede extração, render e o passo da simulação (com o perfil
por fase do solver).

### 5.2 Runtime (`evengia-runtime`)

```powershell
cargo run -p runtime --release -- --projeto <pasta> [--cena C] [--janela 1280x720|tela-cheia]
```

O jogo sem editor: engine em modo `Runtime` (começa tocando), API gRPC local e host de scripts,
interface do projeto (`ui/*.ui.ron`), entrada, render, áudio, saves e opções do jogador. Flags
(`crates/runtime/src/args.rs`):

| Flag | Descrição (do código) |
| --- | --- |
| `--projeto <PASTA>` | Pasta do projeto (obrigatória) |
| `--cena <CENA>` | Cena inicial, relativa ao projeto (substitui a `cena_inicial`): o jogo abre direto nela, sem o menu, e o "Novo jogo" começa nela |
| `--janela <TAMANHO>` | `LARGURAxALTURA` da área de desenho, em pixels da tela (sem contar a escala do Windows), ou `tela-cheia`; de 320×200 a 16384×16384. Se não couber com a moldura, abre sem ela. Padrão: `1280x720` na escala do Windows, ou a tela cheia das opções do jogador |
| `--qualidade <QUALIDADE>` | `baixa`, `media`, `alta`, `ultra` ou `auto` (substitui a das opções; F6 troca em execução) |
| `--placa <NOME>` | Placa de vídeo, pelo nome ou parte dele (`3080`). Não existir é erro. Padrão: a das opções do jogador ou a mais potente |
| `--controle <ARQUIVO>` | Abre o canal de controle local e grava a porta no arquivo; exige a chave em `EVENGIA_CONTROLE_CHAVE`. É o que o MCP e o editor usam |
| `--frames <N>` | Fecha sozinho depois de N quadros |
| `--entrada <ROTEIRO>` | Roteiro de entradas por quadro (RON) |
| `--print-a-cada <N> <PASTA>` | Grava um PNG da janela a cada N quadros |
| `--audio-offline <ARQUIVO>` | Grava a mixagem num WAV em vez de tocar |
| `--porta <PORTA>` | Porta da API gRPC (padrão `EVENGIA_API` ou 47960; ocupada = uma porta livre) |
| `--sem-scripts` | Não sobe o host C# |
| `--modbridge [ENDEREÇO]` | Sobe o adaptador do ModBridge (como no editor; [§5.7](#57-modbridge-adaptador-nativo)) |
| `--dados-jogador <PASTA>` | Controles e opções do jogador (padrão `%APPDATA%/Evengia/<projeto>`) |
| `--saves <PASTA>` | Saves (padrão `<projeto>/.evengia/saves`) |
| `--stats [1\|2\|3]` | Abre com o painel de desempenho: 1 (padrão, sem número) quadros por segundo, 1% low e 0,1% low; 2 também processador, placa, RAM, VRAM e paginação; 3 também o gráfico, o tempo por parte, os engasgos e quem limita. F3 liga e desliga, Ctrl+Shift+Alt+S troca o nível, F4 mostra a depuração. O jogo exportado também aceita. Nível e canto ficam em Opções, Vídeo |
| `--desempenho` | O mesmo que `--stats 3` |
| `--passo-fixo` | Cada quadro avança exatamente um passo da simulação (áudio, câmera e interface avançam o mesmo tempo), em vez de seguir o relógio: execuções automáticas iguais em qualquer máquina |
| `--sem-vsync` | Desliga a sincronia vertical |
| `--log <FILTRO>` | Filtro de log na sintaxe do `RUST_LOG` (sem ele, `RUST_LOG`; padrão `info` com wgpu/naga/egui/eframe/gilrs em `warn`) |

Porta da API: com `--porta`, `127.0.0.1:<porta>`; sem ela, `ServerConfig::from_env` (`EVENGIA_API`
inválido gera aviso e usa a padrão); se a porta estiver ocupada, tenta uma porta livre.

Também: `--ritmo adaptativo|fixo:<ms>|cena` (ritmo da simulação; ver a seção "Ritmos" de
docs/CONTRACTS.md). Teclas: F3 (painel de desempenho) e, com ele aberto, F4 (depuração) e
Shift+F4 (malhas ou partículas); F5 salva, F9 carrega o mais recente, F6 troca a qualidade, F11 tela cheia.

Enquanto o jogo roda, o runtime pede ao motor-llm, se aberto, que reserve memória da placa; a falha não
impede o jogo. O **jogo exportado** é este executável com um `jogo.ron` ao lado: abre só aquele jogo e só
aceita `--janela`, `--qualidade`, `--placa` e `--sem-vsync`; saves, opções e logs ficam em
`%APPDATA%\Evengia\<id do jogo>`.

 Roteiros de verificação do runtime em `crates/runtime/roteiros/` e do editor
em `crates/editor/roteiros/` (os dos projetos de exemplo em `crates/exemplos-verif/roteiros/`).

### 5.3 CLI (`evengia`)

```powershell
cargo run -p cli -- <subcomando> [argumentos]      # ou target\<perfil>\evengia.exe
```

Subcomandos (`crates/cli/src/main.rs`, argumentos em `crates/cli/src/comandos/`):

| Subcomando | Argumentos (do código) |
| --- | --- |
| `novo <pasta>` | projeto básico (modelos de jogo: pelo editor ou por `projeto_criar` do MCP). `--nome <nome>`, `--mcp-absoluto` (grava no `.mcp.json` o caminho absoluto do `evengia-mcp` ao lado deste executável) |
| `abrir [pasta]` | `--cena <cena>`, `--migrar` (reescreve formatos antigos com cópia em `.evengia/migracao/`) |
| `validar [caminhos...]` (apelido `validate`) | `--scripts` (compila os C# com `evengia-scripthost --check`), `--json`, `--estrito` (avisos viram erro) |
| `rodar` (apelido `run`) | `--projeto`, `--headless` (padrão), `--cena`, `--segundos` (padrão 10), `--seed`, `--acao segundo:entidade:acao[:valor[:eixo_x,eixo_y]]` (repetível), `--eventos` (padrão 30), `--json` |
| `empacotar [pasta]` (apelido `pack`) | `--saida <arquivo>` (padrão `<nome>.evpack` na pasta atual) |
| `desempacotar <arquivo> <destino>` (apelido `unpack`) | — |
| `exportar [pasta]` (apelido `export`) | `--destino` (padrão `<projeto>-exportado`, ao lado; dentro do projeto é recusado), `--nome`, `--versao` (padrão `1.0.0`), `--empresa`, `--icone <png\|ico>`, `--sem-zip`, `--substituir`, `--json`; peças de outra instalação: `--runtime`, `--host`, `--assets` |
| `playtest [pasta]` | `--cena <cena>` (repetível) ou `--todas`, `--partidas` (padrão 128), `--tempo-max` (120 s), `--semente`, `--estrategias`, `--variar-mundo`, `--fios`, `--saida` (padrão `.evengia/playtest`), `--replays`, `--sem-png`, `--json`. Critério: `--min-vitorias <PCT>` (sem ele, basta uma vitória), `--max-mediana <S>`, `--exigir-derrota`. `--so-analise` não joga; `--gravadas` joga `testes/*.partida.ron`. Sai com 1 se não passar |
| `teto` | `--projeto`; sem mais nada, mostra o gasto. `--usd <N>`, `--tokens <N>`, `--remover`, `--zerar-gasto`, `--pendentes`, `--encerrar <id> [--usd-real <N>]`. Mudar pede o nome do projeto num terminal; não há opção que pule isso |
| `bench` | `--saida` (padrão `docs/benchmarks`; grava `bench-<data>.json`), `--passos` (padrão 120), `--chamadas` (padrão 2000), `--projeto`, `--sem-gpu`, `--sem-render` |
| `eras` | `--projeto`, `--cena`, `--anos <N>`, `--snapshot <nome>`, `--json` |
| `mundo` | `--projeto`, `--saida` (padrão `cenas/mundo.scene.ron`), `--seed`, `--tamanho`, `--params <arquivo>`, `--sobrescrever` |
| `servidor` | `--projeto`, `--cena`, `--endereco` (padrão `127.0.0.1:47960`, só loopback), `--modo headless\|editor\|runtime` (padrão `headless`), `--mcp` (também o MCP HTTP, publicando `editor.json`), `--mcp-endereco` (padrão `127.0.0.1:47961`), `--sem-render`, `--modbridge [endereço]` |
| `mcp` | os mesmos argumentos do `evengia-mcp` ([§5.5](#55-servidor-mcp-evengia-mcp)) |
| `dist` | `--saida` (padrão `dist`; instalação em `<saida>/evengia-<versão>/`), `--bins` (padrão `$CARGO_TARGET_DIR/release` ou `target/release`), `--compilar` (`cargo build --release -p cli -p editor -p runtime` e `dotnet publish` do host), `--repo`, `--portatil` (monta `evengia-portatil-<versão>/`), `--host <PASTA>` (host de scripts já publicado), `--zip` |

Sem `--projeto`/pasta, os subcomandos procuram `projeto.evengia.ron` subindo a partir da pasta
atual (`mcp::launcher::descobrir_projeto`); se não acharem: "não é um projeto Evengia (falta
projeto.evengia.ron); crie um com `evengia novo <pasta>`". Logs no stderr (`EVENGIA_LOG` ou
`RUST_LOG`; padrão `warn`, `info` para `mcp` e `servidor`). Erros saem como `evengia: <mensagem>`
com código 1.

`evengia servidor` no modo `headless` desliga o host de scripts e liga o voltar no tempo
(120 × 30); nos modos `editor`/`runtime`, sobe o host de scripts. Ele usa `--endereco`, não lê
`EVENGIA_API`.

**Portátil autocontido**: `evengia dist --portatil [--zip]` monta `dist/evengia-portatil-<versão>/`
(executáveis com CRT estática, host de scripts C# autocontido, `assets/`, `templates/` com os modelos de
jogo, `exemplos/` sem `.evengia/`, `docs/`, o add-on do Blender em `tools/evengia-blender/`, os atalhos
`.cmd` e o `LEIA-ME-PORTATIL.md`) para rodar noutra máquina sem instalar nada, e confere as DLLs
importadas (sem VCRUNTIME/MSVCP). `tools/portatil.ps1` compila (perfil `dist`, pasta `target\dist`) e faz o
mesmo pelo PowerShell (`-SemCompilar` usa o que já está compilado; `-Saida <pasta>`). Atalhos, requisitos e
roteiro de testes: [`LEIA-ME-PORTATIL.md`](../tools/portatil/raiz/LEIA-ME-PORTATIL.md).

### 5.4 Servidor gRPC (`api`)

Formas de subir a API: `evengia servidor` ([§5.3](#53-cli-evengia)), o editor, o runtime ou o
exemplo da `api`, que não depende dos binários:

```powershell
cargo run -p api --example servidor -- [--segundos 30] [--porta 47960] [--projeto <pasta>] `
    [--cena cenas/inicial.scene.ron] [--modo editor|runtime|headless] [--sem-scripts]
```

- Sem `--projeto`, cria um projeto temporário do modelo (`%TEMP%\evengia-api-servidor-<pid>`,
  apagado ao sair). Modo padrão `editor`. Fica tocando por `--segundos` (padrão 30) ou até Ctrl+C,
  imprimindo estado a cada 5 s.
- Endereço: `ServerConfig::from_env()` — `EVENGIA_API` (`tcp://127.0.0.1:porta`,
  `127.0.0.1:porta`, `localhost:porta` ou `[::1]:porta`) ou `127.0.0.1:47960`; `--porta` troca só
  a porta. Só loopback: outro endereço é recusado (`PERMISSION_DENIED`). Porta 0 = escolhida pelo
  sistema.
- Ao subir, nos modos Editor e Runtime, a engine sobe o host de scripts apontando para o endereço
  aberto (`--sem-scripts` desliga).
- Serviços: `Engine`, `Simulation`, `Entities`, `Scene`, `Cameras`, `Game`, `Snapshots`, `Media`,
  `Events` (fluxo) e `Scripts` (`proto/evengia/v1/engine.proto`); `Input`, `Audio`, `Ui`, `Physics`,
  `Animation` e `Gameplay` (`gameplay.proto`). `Input` e `Ui` só têm o que dizer com janela. Autor das operações sem
  campo `author`: metadado gRPC `evengia-autor` (padrão `script`). Mensagem máxima: 256 MiB.
- Toda chamada leva a chave da execução no metadado `evengia-chave`; sem ela, `UNAUTHENTICATED`. Com o
  projeto aberto, a chave está em `<projeto>/.evengia/api.json`.
- Clientes: `cargo run -p api --example cliente_grpc -- --endereco tcp://127.0.0.1:47960 --projeto <pasta>`,
  o host de scripts e `grpcurl -H "evengia-chave: <chave>"`.

### 5.5 Servidor MCP (`evengia-mcp`)

O executável fica no crate `cli` (`crates/cli/src/bin/evengia-mcp.rs`; a lógica está em
`mcp::launcher`). O `.mcp.json` do modelo de projeto o registra assim:

```json
{ "mcpServers": { "evengia": { "type": "stdio", "command": "evengia-mcp", "args": ["--projeto", "."] } } }
```

Argumentos (`cli::servidor_mcp::ArgsMcp`):

| Flag | Efeito |
| --- | --- |
| `--projeto <PASTA>` | Pasta do projeto (padrão: procura `projeto.evengia.ron` subindo a partir da atual; se não achar, usa a atual) |
| `--http [ENDEREÇO]` | Servidor Streamable HTTP próprio em vez do stdio (sem valor: `127.0.0.1:47961`; só 127.0.0.1; porta 0 = livre); roda até Ctrl+C |
| `--anunciar` | Com `--http`, publica `<projeto>/.evengia/editor.json` para outro `evengia-mcp` em stdio fazer ponte |
| `--headless` | Ignora o editor aberto e atende no próprio processo |
| `--cena <CENA>` | Cena aberta pela engine headless (padrão: a inicial do manifesto) |
| `--sem-render` | Sem render: as ferramentas de print respondem que não há capturador |

Comportamento sem `--http`: se `editor.json` existir, o pid estiver vivo e a porta responder em
800 ms, faz ponte stdio ↔ HTTP com o editor; senão abre a engine em modo headless no próprio
processo (sob demanda). Protocolo só no stdout; logs no stderr, nível em `EVENGIA_LOG` (ou
`RUST_LOG`), padrão `info`. Endpoint HTTP: `http://127.0.0.1:47961/mcp` (Host e Origin precisam
ser locais).

Exemplo sem a engine (provedor de ferramentas próprio):
`cargo run -p mcp --example servidor_exemplo -- <pasta-do-projeto> [--http 127.0.0.1:0]`.

`evengia mcp` é o mesmo servidor, com os mesmos argumentos (`cli::servidor_mcp::executar`). O
crate `mcp` não declara executável: o `evengia-mcp` fica no `cli` porque precisa do render para
os prints no modo headless.

### 5.6 Host de scripts C# (`evengia-scripthost`)

Normalmente a engine carrega o `evengia-scripthost.dll` dentro do próprio processo. O executável compila (`--check`,
`--compilar`) e, com `EVENGIA_SCRIPTS=processo`, volta a rodar os scripts num processo separado, por gRPC, para
depuração. Para rodar à mão:

```powershell
dotnet run --project scripting/src/Evengia.ScriptHost -- --check --scripts scripting/examples
scripting\src\Evengia.ScriptHost\bin\Debug\net10.0\evengia-scripthost.exe --engine tcp://127.0.0.1:47960 --scripts <pasta>
```

Flags (`scripting/src/Evengia.ScriptHost/HostOptions.cs`; aceitam também `--flag=valor`):

| Flag | Efeito |
| --- | --- |
| `--engine <endereço>` | API gRPC do núcleo (padrão: `EVENGIA_API` ou `tcp://127.0.0.1:47960`) |
| `--chave-stdin` | A primeira linha da entrada padrão é a chave da API (é assim que a engine abre o host). Sem a flag: `EVENGIA_API_CHAVE` ou o `.evengia/api.json` do projeto da pasta de scripts |
| `--scripts <pasta>` | Pasta dos `.cs` (padrão `./scripts`; subpastas `bin`/`obj` e ocultas ignoradas) |
| `--tick-every <N>` | Pede um tick a cada N passos (padrão 1) |
| `--compilar <pasta>` com `--saida <arquivo.dll>` | Compila os scripts para uma DLL, sem o núcleo (é o que a exportação usa). Uma pasta de scripts com `jogo.scripts.dll` roda a DLL e não olha os `.cs` |
| `--check` | Só compila e imprime os diagnósticos `arquivo(linha,coluna): error CS0000: mensagem` (caminho relativo à pasta de scripts); não precisa do núcleo |
| `--once` | Compila, conecta, `OnStart`, primeiro tick, `OnStop` e sai (prazo de 15 s) |
| `--debounce-ms <ms>` | Espera depois de salvar antes de recompilar (padrão 100) |
| `--sync-timeout-ms <ms>` | Prazo das chamadas síncronas dos scripts (padrão 1000, mínimo 10) |
| `--parent-pid <pid>` | Encerra quando esse processo terminar |
| `--verbose`, `-v` | Mostra também as linhas de depuração |
| `--help`, `-h`, `-?`, `/?` | Ajuda |

`--check`, `--once` e `--compilar` não combinam entre si. Comandos no console (entrada padrão): `recarregar`, `estado`,
`sair`. Códigos de saída: `0` ok; `1` erro de compilação; `2` uso inválido; `3` núcleo
inacessível (`--once`). Exemplos de scripts em `scripting/examples/`:
`Contador.cs`, `NpcSauda.cs`, `PortaComChave.cs`, `PortaComAlavanca.cs`, `InimigoFoge.cs`,
`TorreVigia.cs` e `PlacarCorrida.cs`. A API do SDK está resumida no
[GUIA.md §14](GUIA.md#14-scripts-c-com-recarga-a-quente).

Núcleo falso para testar o host sem a engine (`scripting/tools/Evengia.FakeEngine`):

```powershell
dotnet run --project scripting/tools/Evengia.FakeEngine -- [--port N] [--control-port N] [--step-hz N] `
    [--pausado] [--sem-mundo-demo] [--projeto <nome>]
```

`--port` padrão: a porta de `EVENGIA_API` ou 47960 (0 = livre); `--control-port` abre uma API
HTTP/1 de controle em JSON (`GET /estado`, `/vars`, `/scripts`, `/logs?max=N`, `/entidades`,
`/operacoes`, `/acoes`, `/eventos`; `POST /vars/{nome}`, `/eventos`, `/play`, `/pausa`, `/sair`);
`--step-hz` 1 a 1000 (padrão 60).

### 5.7 ModBridge (adaptador nativo)

O adaptador está em `crates/api/src/modbridge/` (CONTRACTS §8): `api::ModBridgeServer` serve o
Control API de `proto/modbridge/v1/control.proto` (protocolo 1.9) em `127.0.0.1:47910`
(`PORTA_PADRAO_MODBRIDGE`, só loopback); o host do
[ModBridge](https://github.com/evmach-os/modbridge) conecta com
`MODBRIDGE_CONTROL=tcp://127.0.0.1:47910`. Capacidades extras: `sim.batch_agents`,
`sim.snapshot`, `sim.fast_forward`, `sim.genome`. Para subir:

```powershell
cargo run -p api --example modbridge_ponte -- [--segundos 120] [--porta 47910] [--autoteste]
pwsh crates/api/tools/modbridge_demo.ps1   # sobe o exemplo e roda o host do ModBridge contra ele
```

O exemplo abre uma cena de demonstração em modo Runtime, a API gRPC (porta livre) e o adaptador,
e imprime `EVENGIA_MODBRIDGE_PRONTO control=... api=...`; `--autoteste` roda um cliente Rust do
Control API (sessão, jogador, NPC, companheiro, percepção).

Nos executáveis o adaptador sobe com `--modbridge [endereço]` (`evengia-runtime`,
`evengia-editor`, `evengia servidor`), com `EVENGIA_MODBRIDGE` definida ou com
`configuracoes: {"modbridge": true}` (ou o endereço) no `projeto.evengia.ron`; sem endereço, usa
o de `EVENGIA_MODBRIDGE` ou `127.0.0.1:47910`. O endereço sai no log (no editor também na barra
de avisos e no painel Scripts). Para conferir um adaptador já no ar:

```powershell
cargo run -p api --example modbridge_ponte -- --ping [tcp://127.0.0.1:47910] [--npcs 10]
```

(`Session.ListSessions` + `Session.Ping`; com `--npcs S`, quanto cada NPC andou em S segundos.)

### 5.8 IA de linguagem e geração (motor-llm)

Opcional ([motor-llm](https://github.com/evmach-os/motor-llm)). O cliente é o crate `motor`; endereço, regras de
gasto e escolha de modelo em [IA.md §10](IA.md#10-ia-de-linguagem-e-geração-o-motor-llm). Testes:

```powershell
cargo run -p agents --example motor_llm            # motor de verdade; sem ele informa "motor-llm indisponível" e sai com sucesso
cargo run -p agents --example motor_llm_simulado   # motor simulado no próprio processo (pipe + TCP)
```

## 6. Variáveis de ambiente

Leituras de ambiente de `crates/` e `scripting/` (fora as de diagnóstico de cada exemplo) (busca por `env::var`,
`var_os`, `EnvFilter` e `Environment.GetEnvironmentVariable`), mais a `MODBRIDGE_CONTROL` do
contrato, lida pelo host do ModBridge:

| Variável | Lida em | Efeito |
| --- | --- | --- |
| `EVENGIA_API` | `api::grpc::ServerConfig::from_env` (servidor: exemplo `servidor`, sessão do editor, runtime sem `--porta`); `Evengia.Sdk.EngineAddress.Resolve` (cliente C#: host de scripts sem `--engine`); `Evengia.FakeEngine` (porta padrão). `evengia servidor` não lê (usa `--endereco`) | Endereço da API gRPC, `tcp://127.0.0.1:porta`. No servidor, só loopback; vazio = padrão `127.0.0.1:47960` |
| `EVENGIA_API_CHAVE` | `Evengia.Sdk.EngineKey.Find` | Chave da API para um cliente C# do usuário, quando ele não roda dentro do projeto |
| `EVENGIA_SCRIPTS` | `api::scripts` | `processo` = scripts C# no host separado, por gRPC (depuração). Padrão: dentro do processo |
| `EVENGIA_SEM_SOM` | `audio::AudioEngine::novo` | Em `1`, runtime, editor e jogo exportado não abrem o dispositivo de som. Vale para os processos filhos; `--audio-offline` continua gravando |
| `EVENGIA_SCRIPTHOST` | `api::scripts::find_script_host` | Caminho do executável do host (`.exe` ou `.dll`, este rodado com `dotnet`). Se apontar para arquivo inexistente: aviso e segue a busca |
| `EVENGIA_LOG` | `cli::logs::iniciar_logs` (`evengia-mcp` e todos os subcomandos do `evengia`) | Filtro de log do terminal (sintaxe `EnvFilter`); tem prioridade sobre `RUST_LOG` |
| `RUST_LOG` | `api::init_tracing` (exemplos da `api`, `evengia-editor`); `cli::logs` (se `EVENGIA_LOG` faltar); `evengia-runtime` (se `--log` faltar) | Filtro de log do terminal; padrão `info` (runtime: `info` com wgpu/naga/egui em `warn`; `evengia`: `warn`) |
| `MOTORLLM_ENDERECO` | `motor` (`VARIAVEL_ENDERECO`) | Endereço do motor-llm (`pipe://nome` ou `tcp://host:porta`) |
| `EVENGIA_PLACA` | `render::placa` (editor, render sem janela), `evengia-runtime` | Nome, ou parte dele, da placa de vídeo. No runtime vale como `--placa`: ganha das opções do jogador e, se não existir, é erro. Nos outros, não achada = aviso e a mais potente |
| `EVENGIA_MODELOS` | `api::modelos_de_jogo` | Pasta dos modelos de jogo (padrão: `templates/jogos` ao lado ou acima do executável, ou no repositório) |
| `EVENGIA_RUNTIME` | `mcp::jogo` | Executável do `evengia-runtime` que `jogo_abrir` e "Jogar em janela" usam |
| `EVENGIA_CONTROLE_CHAVE` | `evengia-runtime --controle` | Chave da sessão do canal de controle; quem abre o jogo a define |
| `EVENGIA_BLENDER`, `EVENGIA_BLENDER_ADDON` | `blender::instalacao` | Executável do Blender (ganha do caminho de Ferramentas externas do editor) e pasta do add-on |
| `WGPU_BACKEND` | `render` (`Renderer::new_headless`, via `wgpu::InstanceDescriptor::new_without_display_handle_from_env`) | Escolhe o backend do wgpu no render headless (ex.: `dx12`, `vulkan`) |
| `CARGO_TARGET_DIR` | `evengia dist` (padrão de `--bins`: `<alvo>/release`); `exemplos-verif` (pasta de trabalho `<alvo>/exemplos-verif/<nome>`); exemplo `ui_print` (saída `<alvo>/ui_print/`) | Diretório alvo do Cargo (padrão `target`) |
| `EVENGIA_AUDIO_SAIDA` | exemplos `fala_sincronizada`, `fisica_offline`, `musica_dinamica` do `audio` | Pasta dos WAV gerados (padrão `%TEMP%\evengia-audio`) |
| `BENCH_MAXSUB` | exemplo `bench` do `sim-core` | Teto de subpassos (`max_substeps`) na medição da GPU |
| `BENCH_DETALHE` | exemplo `bench` do `sim-core` | Se definida, imprime o custo de codificação/envio da GPU por passo |
| `EVENGIA_GYM_PASTA` | `crates/agents-py/python/exemplo_gym.py` | Pasta do `evengia_gym.pyd` |
| `ProgramFiles`, `ProgramW6432`, `ProgramFiles(x86)`, `LOCALAPPDATA` | `editor::ferramentas::deteccao` | Pastas onde o editor procura o Blender |
| `EVENGIA_DADOS` | crate `pastas`, usado por editor, runtime, jogo exportado, `evengia` e `evengia-mcp` | Pasta de tudo o que é do usuário (preferências, opções, controles, saves, decisões sobre IA, cache dos jogos exportados). Vence o `portatil.txt` ao lado do programa, que deixa os dados em `dados/`. Sem os dois, `%APPDATA%\Evengia` e, para o cache, `%LOCALAPPDATA%\Evengia`. O log diz a pasta ao abrir. Testes devem usá-la sempre: trocar a variável `APPDATA` não tem efeito |
| `EVENGIA_MODBRIDGE` | `api::ModBridgeConfig::requested` (`api::modbridge::ENV_MODBRIDGE`), nos executáveis (`evengia-runtime`, `evengia-editor`, `evengia servidor`) | Endereço do adaptador do ModBridge (`tcp://127.0.0.1:porta`; só loopback). Definida, também liga o adaptador; `--modbridge <endereço>` ganha dela ([§5.7](#57-modbridge-adaptador-nativo)) |
| `EVENGIA_PERFIL` | `editor::app` | Definida, o editor escreve no log o detalhe do tempo do quadro a cada 60 quadros |
| `EVENGIA_SIM_GPU` | `api::engine` | `0` deixa o passo da simulação na CPU; `1`, na GPU (para medidas). Sem ela, com GPU compatível, a cena mede CPU e GPU na primeira abertura e fica com a mais rápida; se a mesma placa também desenha, a GPU só vence com folga. Com menos de 1500 partículas, CPU. A medida fica no cache do usuário (`motor-da-simulacao.json`): a mesma cena abre sempre com o mesmo motor, e apagar o arquivo faz medir de novo. A escolha vai no snapshot e no replay. Ganho: a medir (fase 11) |
| `MODBRIDGE_CONTROL` | host do ModBridge (outro repositório); definida por `crates/api/tools/modbridge_demo.ps1` | `tcp://127.0.0.1:47910` para o host achar o adaptador |

Variáveis de compilação (`CARGO_MANIFEST_DIR`, `CARGO_FEATURE_LLM`, `CARGO_PKG_VERSION`) são do
Cargo e não precisam ser definidas. Os símbolos `EVENGIA` e `EVENGIA_SCRIPT` em
`ScriptCompiler.cs` são símbolos de pré-processador dos scripts C#, não variáveis de ambiente.

## 7. Portas e arquivos

| O quê | Endereço / caminho | Origem no código |
| --- | --- | --- |
| API gRPC | `127.0.0.1:47960` (`EVENGIA_API`) | `api::grpc::PORTA_PADRAO` |
| MCP HTTP | `127.0.0.1:47961`, caminho `/mcp` | `mcp::http::ENDERECO_PADRAO`, `editor::claude::PORTA_MCP` |
| ModBridge Control API | `127.0.0.1:47910` (`EVENGIA_MODBRIDGE`) | `api::modbridge::PORTA_PADRAO_MODBRIDGE`; abrem a porta o exemplo `modbridge_ponte` e os executáveis com `--modbridge`, `EVENGIA_MODBRIDGE` ou `configuracoes.modbridge` (**alpha**, [§5.7](#57-modbridge-adaptador-nativo)) |
| motor-llm | `\\.\pipe\motor-llm` ou `127.0.0.1:47950` | `motor` (`PIPE_PADRAO`, `PORTA_PADRAO`) |
| Canal de controle do jogo | `127.0.0.1`, porta livre | `runtime::controle` |
| Blender | `127.0.0.1`, porta livre | `blender::sessao` |
| Manifesto do projeto | `<projeto>/projeto.evengia.ron` | `world::project::MANIFEST_FILE` |
| Estado derivado | `<projeto>/.evengia/` (fora do pacote) | `world::project::STATE_DIR` |
| Endereço e chave da API aberta | `<projeto>/.evengia/api.json` | `api::chave` |
| Anúncio do editor aberto | `<projeto>/.evengia/editor.json` (`{"mcp_http": "...", "pid": ...}`) | `mcp::editor` |
| Índice de arquivos | `<projeto>/.evengia/cache/indice.ron` | `Project::rebuild_caches` |
| Cache de importação | `<projeto>/.evengia/cache/particles/<blake3>.evpart` | `import::database` |
| Cache de modelos com malha | `<projeto>/.evengia/cache/modelos/<blake3>.evmodelo` | `import::modelo` |
| Cache de campos de distância | `<projeto>/.evengia/cache/campos/` | `world::ext::rigidos::campos` |
| Modelo de IA por função | `<projeto>/.evengia/ia-modelos.json` | `motor::Escolhas` |
| Sessões do estúdio | `<projeto>/.evengia/estudio/<id>/` | `estudio::registro` |
| Jogos exportados | `<projeto>-exportado/`, ao lado do projeto | `exportar::destino_padrao` |
| Relatórios de teste de fase | `<projeto>/.evengia/playtest/` | `agents::playtest` |
| Conflitos do desfazer de arquivos | `<projeto>/.evengia/historico/conflitos/` | `api` |
| Procedência dos assets | `<projeto>/assets/procedencia.ron` | `exportar::procedencia` |
| Modo autônomo, teto e gastos | `%APPDATA%\Evengia\ia\<blake3 do caminho>.ron` | `mcp::consentimento` |
| Opções do jogador | `%APPDATA%\Evengia\<projeto>\opcoes.ron` | `runtime::opcoes` |
| Snapshots | `<projeto>/.evengia/snapshots/` | `api::SNAPSHOTS_DIR` |
| Replays | `<projeto>/.evengia/replays/` | `api::REPLAYS_DIR` |
| Eras | `<projeto>/.evengia/eras/timeline.ron` e `<nome>.evsnap` | `world::timeline::ERAS_DIR` |
| Memória compartilhada | `<projeto>/.evengia/shm/particles.bin` | `api::SHM_REL_PATH` |
| Regiões em disco (LOD) | `<projeto>/.evengia/regioes/<cena>/<instância>/region_<x>_<y>_<z>.evreg` | `world::ext::lod` |
| Permissões do MCP | `<projeto>/.evengia/mcp-permissoes.ron` | `mcp::permissions::ARQUIVO_PERMISSOES` |
| Histórico do MCP | `<projeto>/.evengia/mcp-historico.log` | `mcp::history::ARQUIVO_HISTORICO` |
| Saves do runtime | `<projeto>/.evengia/saves` (padrão de `--saves`) | `crates/runtime/src/args.rs` |
| Cópias da migração | `<projeto>/.evengia/migracao/` (`evengia abrir --migrar`) | `crates/cli/src/comandos/projeto.rs` |
| Benchmarks | `docs/benchmarks/bench-<data>.json` (`evengia bench`) | `crates/cli/src/comandos/bench.rs` |
| Instalação | `dist/evengia-<versão>/` (`evengia dist`) | `crates/cli/src/comandos/dist.rs` |
| Controles do projeto | `<projeto>/controles.ron` | `game::input::ARQUIVO_CONTROLES` |
| Controles do jogador | `%APPDATA%\Evengia\<projeto>\controles.ron` | `game::input` |
| Ferramentas externas (editor) | `%APPDATA%\Evengia\ferramentas.ron` | `editor::ferramentas::estado` |
| Pacote | `*.evpack` (zip, sem `.evengia/`, caches, `bin/`, `obj/` nem temporários) | `world::project::pack` |

## 8. Exemplos executáveis por crate

Comando: `cargo run -p <crate> --example <nome> [--release] [-- args]`. Descrições tiradas do
cabeçalho `//!` de cada arquivo em `crates/*/examples/`. Muitos são pesados: use `--release`
quando o cabeçalho indicar.

### `sim-core`

| Exemplo | O que faz |
| --- | --- |
| `cenas_referencia` | Cenas de referência por fenômeno (2D/3D) com métricas: `-- <cena> [--2d\|--3d]`; cenas `pilha`, `rigido`, `mole`, `bandeira`, `corda`, `liquido`, `granular`, `gas`, `musculo`, `misto`, `calor`, `colisores`, `sono`, `api`, `todas` |
| `determinismo` | Mesma cena várias vezes comparando `state_hash`; 1 thread × todas; snapshot no meio: `-- [--2d] [passos]` |
| `bench` | Partículas por segundo na CPU (e GPU com `--features gpu`): `--release -- [--sizes 10000,50000] [--steps 60] [--liquid 0.3] [--cpu-only] [--gpu-only] [--json saida.json]` |
| `perfil` | ms por passo e por fase em cenas de jogo (CPU; GPU com `--features gpu`) |
| `agua_barragem` | Rompimento de barragem: mede se a água escoa como líquido |
| `raio_espesso` | Raio com espessura contra um chão de partículas |
| `gpu_vs_cpu` | Erro de posição GPU × CPU após N passos: `--release --features gpu -- [passos]` |

### `materials`

| Exemplo | O que faz |
| --- | --- |
| `materiais` | Carrega a biblioteca, lista materiais/compostos/regras, valida e mostra erros `arquivo:linha:coluna` e a migração de um v0 |
| `transicoes` | Gelo → água, ignição de madeira seca × molhada, terra → lama |
| `recarga` | Recarga a quente de um material numa pasta temporária |
| `fogo_vegetacao` | Fogo em capim e árvore viva (radiação e coluna da chama com o vento): velocidade da frente a favor e contra o vento, encosta, capim molhado, copa sobre capim: `--release -- [capim\|morro\|molhado\|arvore]` |

### `sim-lod`

| Exemplo | O que faz |
| --- | --- |
| `lod_troca` | Agregação/desagregação direta e `LodManager` com o foco se afastando (massa, energia, corpo importante) |
| `streaming` | Câmera atravessando 40 regiões 2D; regiões vão para disco (`.evreg`) e voltam no tempo do mundo |
| `eras_agregado` | 100 anos de uma grade 32 × 32 no agregado (enchente, incêndio): `--release` |

### `nav`

| Exemplo | O que faz |
| --- | --- |
| `nav_2d` | Plataforma 2D com pulos e quedas: `--release` |
| `nav_3d` | Terreno 3D com lago, lama e encosta; humano × nadador: `--release` |
| `nav_dinamico` | Parede destruída, construção, enchente: reconstrução local < 1 s: `--release` |
| `nav_fogo` | Área em chamas evitada; campo de fluxo para 200 NPCs: `--release` |
| `nav_regioes` | Rotas hierárquicas entre regiões agregadas: `--release` |

### `bodies`

| Exemplo | O que faz |
| --- | --- |
| `humano_em_pe` | Humano gerado com controlador de equilíbrio por 10 s |
| `criatura_anda` | Quadrúpede com marcha por CPG |
| `marcha_animada` | Marcha animada de um humano e de um quadrúpede |
| `diagnostico_locomocao` | Diagnóstico físico da locomoção num chão plano |
| `musculo_hill` | Curvas do modelo de Hill e braço levantando 3 kg |
| `empurrao_gesto` | Gesto animado + empurrão e recuperação |
| `rosto` | Visemas de uma frase em português e expressões |

### `generators`

| Exemplo | O que faz |
| --- | --- |
| `gerar_terreno` | Terreno procedural, camadas e partículas de solo |
| `gerar_arvore` | Árvores por espécie e idade |
| `rocha` | Rochas por SDF + ruído, queda e fratura |
| `sdf` | Forma SDF em RON → asset → queda |
| `worldgen` | Mundo de 4 × 4 km, biomas, rios, vilas, PNG do mapa: `--release -- [<seed> <saida.png> <resolucao_m>]` |
| `construcao_casa` | Construções com ligantes: casas de tijolo, pedra e madeira, impacto, montagens avulsas e incêndio (`--release -- [tijolo\|madeira\|pedra\|impacto\|parede\|fogo\|fogo_pedra\|barraca\|tenda\|cerca\|lenha\|chamine\|piso\|telhado\|parede_madeira\|parede_alvenaria\|fundacao]`; variáveis `MATERIAL`, `VELOCIDADE`, `MAX_S`, `BLOCO_S`, `PERFIL=1`) |
| `construcao_ponte` | Pontes de peças com ligantes: madeira inteira com carga de 600 kg, madeira quebrada, pedra em arco (`--release -- [madeira\|quebrada\|pedra]`) |

### `import`

| Exemplo | O que faz |
| --- | --- |
| `gerar_amostras` | Escreve `assets/samples/cena.glb` (GLB montado à mão) — grava no repositório |
| `importar_glb` | Importa `assets/samples/cena.glb` (rode `gerar_amostras` antes) e testa o cache |
| `converter_makehuman` | Converte a malha base do MakeHuman para o formato da engine |
| `importar_mhm` | `assets/samples/humano.mhm` → `BodyParams` |
| `importar_osim` | `assets/samples/perna2d.osim` → `BodyDef` |
| `watcher` | Observador de arquivos e reimportação |

### `world`

| Exemplo | O que faz |
| --- | --- |
| `projeto` | Cria projeto do modelo, valida, empacota/desempacota, recusa caminhos fora, migração |
| `cena_roundtrip` | Cena com todos os tipos de entidade: salvar/carregar/validar, migração do formato 0 |
| `mundo_completo` | Cena `mundo_completo` com todas as extensões padrão por 10 s, recarga a quente |
| `criatura_lama` | Chuva, terra virando lama e criatura andando: `--release` |
| `clima` | 24 h simuladas: ciclo térmico, chuva, evaporação, nascente, vento |
| `snapshot_replay` | Replay com verificação de hash, replay adulterado, snapshot, voltar no tempo, eras |
| `eras_100_anos` | 100 anos com `fast_forward_era` e três pontos reabertos da linha do tempo |
| `editor_desfazer` | Operações de autores diferentes, desfazer/refazer, histórico |
| `prefab` | Prefabs, herança viva, aninhados, regras de jogo do prefab |
| `sentidos` | Visão por raios e audição de um humano |
| `construcao_cenas` | Construções de peças reais nas cenas do modelo de projeto |
| `fala_visemas` | Fala de jogo → visemas no rosto do falante |
| `perfil_mundo` | Perfil do `World::step` por fase |
| `mundo_gerado` | Região do `worldgen` como mundo ativo |
| `worldgen_cena` | Mundo de 16 km² como cena autoral, regeneração preservando edições: `--release` |

### `game`

| Exemplo | O que faz |
| --- | --- |
| `fase_regras` | Fase 3D lida de `examples/dados/fase_vila.scene.ron`: diálogo, chave, porta, vitória |
| `fase_2d` | Os mesmos blocos de fase em 2D |
| `derrota_e_checkpoint` | Afogamento/queimadura por condições da simulação, checkpoint e derrota |
| `roteiro` | Linha do tempo de cena e máquina de estados de missão |
| `condicoes` | Linguagem de condições com erros posicionados |
| `controles` | Mapeamento de controles, conflitos, persistência |
| `analise` | Análise estática de uma fase com problemas de propósito |

### `ui`

| Exemplo | O que faz |
| --- | --- |
| `ui_layout` | Layout de todas as telas do modelo em várias resoluções: `--release` |
| `ui_hud` | HUD reagindo às variáveis de jogo: `--release` |
| `ui_navegacao` | Navegação só por teclado e só por controle: `--release` |
| `ui_print` | Telas em PNG fora da tela: `--release [pasta-de-saida]` (padrão `<CARGO_TARGET_DIR ou target>/ui_print/`) |
| `ui_recarga` | Recarga a quente da pasta `ui/` |

### `render`

| Exemplo | O que faz |
| --- | --- |
| `visualizador_2d` | Janela eframe com simulação 2D ao vivo: `--release [-- --frames N]` |
| `print_headless` | Prints headless da cena de teste nos presets: `--release [-- --largura 1280 --altura 720]` |
| `cameras` | Todos os modos de câmera com transições, PNG por modo: `--release` |
| `debug_views` | Uma imagem por visualização de depuração: `--release` |
| `perfil_quadro` | Mede extração, render e passo de um projeto sem janela (veja [§5.1](#51-editor-evengia-editor)) |
| `cena_malhas`, `humano_malha`, `mundo_aberto_longe`, `interpolacao_visual` | Prints de malhas, do humano, do mundo ao longe e da interpolação entre passos |
| `extrair_mundo` | Extração `World → RenderScene` das cenas do modelo: `--release` |
| `prints_exemplo` | Sequência de prints de projetos sem janela, como o editor mostra: `--release [-- projeto ... --prints 30 --cada 3 --largura 1280 --altura 720 --saida PASTA --orbita --sonda ENTIDADE]` (veja abaixo) |

Os PNGs vão para `target/a-render/prints/` na raiz do repositório.

**Prints de um exemplo a cada N quadros** (`prints_exemplo`): sem projeto, roda todos os de
`exemplos/`; cada um vai para `target/prints-exemplos/<nome>/`. Por padrão são 30 prints, 1 a
cada 3 quadros (1 quadro = 1 passo, como no jogo a 60 quadros/s); o print 0 é o mundo como
abre, antes de tocar. Na pasta: `print_00.png`…, `folha.png` (todos numa imagem só) e
`prints.md`, com a tabela dos prints (partículas, triângulos, tempo de extração, folhas e
sólidos reconstruídos) e o **diagnóstico da partida**: a velocidade máxima das partículas de
cada entidade nos quadros 1, 3 e 10. Algo que nasce parado e sai a metros por segundo está
sendo expulso de uma sobreposição (com o chão, o terreno ou outra entidade). `--sonda
ENTIDADE` lista as 12 partículas mais rápidas dessa entidade com a vizinha mais próxima (de que
entidade e quanto se sobrepõem) e a distância até o colisor mais perto, para achar o que
expulsa. `--orbita` gira a câmera em volta da cena.

```
cargo run -p render --release --example prints_exemplo -- fase-3d --sonda corrego
```

### `audio`

| Exemplo | O que faz |
| --- | --- |
| `ao_vivo` | Toca no dispositivo real por 3 s (sem dispositivo, informa e sai com sucesso) |
| `fisica_offline` | Sons físicos offline, pico ≤ 1,0, determinismo bit a bit, WAV |
| `musica_dinamica` | Transições de música com crossfade de potência constante |
| `fala_sincronizada` | Falas sincronizadas com a linha do tempo |
| `gerar_amostras` | Gera as amostras sintéticas de `assets/audio/` e `musica.rules.ron`: `[pasta_de_saida]` |

### `api`

| Exemplo | O que faz |
| --- | --- |
| `servidor` | Engine + API gRPC (ver [§5.4](#54-servidor-grpc-api)) |
| `cliente_grpc` | Percorre todos os serviços e mede latência; sem `--endereco` sobe a engine no próprio processo (porta livre) |
| `navegacao` | Navegação na engine (extensão `nav`) |
| `ritmos` | Ritmos de simulação, entradas e quadros |
| `modbridge_ponte` | Adaptador do ModBridge (ver [§5.7](#57-modbridge-adaptador-nativo)) |
| `headless_pool` | N mundos em paralelo: `--release -- [--instancias 256] [--passos 600] [--cena ...]` |
| `scripts_ao_vivo` (crate `scripts`) | Engine + C# de verdade com hot reload medido (rode `dotnet build scripting/Evengia.Scripting.sln` antes) |

### `mcp`

| Exemplo | O que faz |
| --- | --- |
| `servidor_exemplo` | Servidor MCP com provedor próprio: `-- <pasta-do-projeto> [--http 127.0.0.1:0]` |

### `agents`

| Exemplo | O que faz |
| --- | --- |
| `vec_env` | 256 pêndulos e 256 carrinhos em lote, buffers `EVAG`, snapshot: `--release` |
| `neuroevolucao` | Neuroevolução no pêndulo, checkpoint, exportação ONNX: `--release -- [gerações]` |
| `es_refino` | OpenAI-ES e aprendizado individual/cultural: `--release -- [iterações]` |
| `onnx_roundtrip` | Exporta/reimporta ONNX e lê um grafo no formato do `torch.onnx.export` |
| `gpu_lote` | Inferência de 4096 agentes na GPU × CPU: `--release` |
| `fase2_criatura` | Criatura aprendendo a andar na lama (grava `target/a-ai/politicas/criatura.onnx`) |
| `politica_no_jogo` | Política ONNX rodando dentro da engine (precisa do `.onnx` do `fase2_criatura`) |
| `humano_anda` | Humano do MPFB com músculos do OpenSim andando por controlador treinado |
| `sentidos_agente` | Visão e audição na observação do agente: `--release` |
| `genoma` | Genoma, mutação, cruzamento, eras num mundo de brinquedo: `--release -- [eras]` |
| `eras_evolucao` | 100 anos de evolução de uma espécie no mundo agregado |
| `playtest_fase`, `playtest_impossivel` | Teste automático de uma fase vencível e de duas impossíveis |
| `builder_vila`, `builder_motor_simulado` | Construção assistida, com o motor real ou regras, e com motor simulado |
| `experimentos_demo` | Experimentos em segundo plano |
| `marcha_mao` | Controlador de marcha feito à mão nos ambientes de corpo |
| `motor_llm` / `motor_llm_simulado` | Cliente do motor-llm (real / simulado) |

Os exemplos de treino do `agents` gravam em `target/a-ai/` na raiz do repositório.

### `runtime`

| Exemplo | O que faz |
| --- | --- |
| `projeto_verificacao` | Monta um projeto para exercitar o runtime (fases 3D e 2D com regras, áudio, música): `-- <pasta-nova>`; depois `evengia-runtime --projeto <pasta-nova> --cena cenas/verificacao_3d.scene.ron` |

### `exemplos-verif`

| Exemplo | O que faz |
| --- | --- |
| `verificar_projetos` | Valida e roda em headless os projetos de `exemplos/` e os modelos de `templates/jogos/`, com as partidas deles (cópia em `<CARGO_TARGET_DIR>/exemplos-verif/<nome>`): `--release -- [projeto...] [--so-validar]`; código 1 se algum falhar |
| `gerar_falas` | Gera as falas dos projetos de exemplo por síntese de formantes (`exemplos/<projeto>/audio/falas/*.wav`) |
| `sondar_terreno` | Imprime a altura do chão numa grade para posicionar coisas à mão: `--release -- <projeto> [cena] [passo_m] [x0 x1 z0 z1]` |
| `gerar_mundo_aberto` | Gera `exemplos/mundo-aberto/cenas/mundo.scene.ron` (16 km² do worldgen + viajante, aldeões e rotina): `--release -- [--contar] [seed]` |
| `perfil_cena` | Mede o custo do passo de uma cena com e sem cada extensão (materiais, níveis de detalhe, navegação): `--release -- <projeto> [cena] [passos]` |
| `teste_marcha` | Mede quanto um corpo anda com `andar` ou com a navegação: `--release -- <projeto> <entidade> [segundos] [subpassos] [iterações] [--nav x z]` |
| `sondar_construcoes` | Mostra, ao abrir e depois de cada passo, as partículas das entidades cujo id contém o filtro (quantas, caixa, centro, corpos, velocidade máxima): `--release -- <projeto> <filtro> [passos]` |

## 9. Solução de problemas

Mensagens reais emitidas pelo código, com a causa e o que fazer.

| Sintoma / mensagem | Onde | Causa e solução |
| --- | --- | --- |
| `nenhum adaptador GPU disponível: ...` / `falha ao criar o dispositivo GPU: ...` / `GPU sem suporte suficiente: ...` | `sim_core::gpu::GpuError` | Sem adaptador wgpu ou limites insuficientes (buffers storage por estágio). Atualize o driver, confira DX12/Vulkan; a simulação na CPU continua funcionando |
| `nenhum adaptador de GPU disponível: ...` / `falha ao criar o dispositivo de GPU: ...` | `render::RenderError` | Render headless sem GPU. Tente `WGPU_BACKEND=dx12` ou `vulkan`; prints pela API ficam indisponíveis (`Media.Screenshot` → `FAILED_PRECONDITION` sem capturador) |
| `não foi possível abrir 127.0.0.1:47960: ...` (`ApiError::FailedPrecondition`) | `api::GrpcServer::start` | Porta ocupada (outra engine, editor ou FakeEngine). Feche o outro processo ou use outra porta (`EVENGIA_API=tcp://127.0.0.1:<porta>` ou `--porta`) |
| `não foi possível escutar em 127.0.0.1:47961: ...` (`McpError::Http`) | `mcp::http::HttpServer::iniciar` | Porta do MCP ocupada (provavelmente o editor). Use outra porta em `--http` ou `--http 127.0.0.1:0` |
| `a API só escuta em loopback (127.0.0.1 ou ::1); recusado '...'` (`ApiError::PermissionDenied`) | `api::grpc::parse_address` | `EVENGIA_API` apontando para endereço de rede. Use `127.0.0.1`, `localhost` ou `[::1]` |
| `endereço ... recusado: o servidor MCP só escuta em 127.0.0.1` | `mcp::McpError` | `--http` com endereço que não é 127.0.0.1 |
| `host de scripts (evengia-scripthost) não encontrado: defina EVENGIA_SCRIPTHOST ou compile scripting/; seguindo sem scripts` | `api::Engine::start_script_host` | Compile `dotnet build scripting/Evengia.Scripting.sln` ou defina `EVENGIA_SCRIPTHOST`. A engine segue sem scripts |
| `EVENGIA_SCRIPTHOST aponta para '...', que não existe` | `api::scripts::find_script_host` | Corrija o caminho (a busca continua nos outros lugares) |
| `não foi possível iniciar <exe>: ...` (`ApiError::Internal`; o servidor registra `host de scripts não subiu: ...`) | `api::Engine::start_script_host`, `GrpcServer::start` | Falha ao criar o processo. Se o host achado é um `.dll`, a engine roda `dotnet <dll>`: sem o .NET 10 no PATH dá este erro. Instale o SDK/runtime ou aponte `EVENGIA_SCRIPTHOST` para o `.exe` |
| Saída de erro do host aparecendo como `[scripthost] ...` (aviso) | `api::scripts` | Falha ao subir ou exceção do runtime .NET; rode o host à mão com `--verbose` |
| `evengia-scripthost: --check e --once não combinam` / `opção desconhecida: ...` (código 2) | `HostOptions` | Uso inválido da linha de comando |
| Código 3 com `--once` | `Evengia.ScriptHost` | Núcleo inacessível: suba a engine/servidor ou a FakeEngine e confira `--engine` |
| `endereço do núcleo inválido: "..." (esperado tcp://127.0.0.1:47960)` | `Evengia.Sdk.EngineAddress` | `EVENGIA_API` ou `--engine` mal formado |
| `caminho '...' sai da pasta do projeto (uso de '..')` / `... é absoluto e fica fora da pasta do projeto` / `... passa por um link que leva para fora da pasta do projeto` | `world::project::PathError` | Todo caminho de projeto é relativo à pasta dele; mova o arquivo para dentro do projeto |
| `acesso recusado: ... fica fora da pasta do projeto (...); o MCP só lê e escreve dentro dela` / `acesso recusado: ... é protegido (...)` | `mcp::SandboxError` | O MCP não lê fora do projeto nem escreve em `.evengia`, `.claude`, `.git`, `.mcp.json` |
| `'...' não é um projeto Evengia (falta projeto.evengia.ron)` | `world::Project::open` | Pasta errada; aponte para a raiz do projeto |
| `a pasta do projeto ... não existe` | `mcp::launcher::descobrir_projeto` | `--projeto` inválido no `evengia-mcp` |
| `versão N do formato X não suportada (esta engine lê até M)` | `world::WorldError::Versao` | Arquivo gravado por engine mais nova; atualize a engine |
| `...: corpo corrompido: ...` / `...: cabeçalho inválido: ...` / `não é um arquivo ... (cabeçalho '...' esperado)` | `world::format` (snapshot/replay) | Arquivo em `.evengia/` danificado. Apague o arquivo (ou a pasta `.evengia/`) e reabra |
| `cache ... descartado: ...` (aviso) | `import::database` | Cache `.evpart` ilegível; é refeito sozinho |
| `editor.json ignorado: ...` / `editor.json aponta para o processo N, que não está rodando; usando o modo headless` / `o editor anunciado em ... não respondeu; usando o modo headless` | `mcp::editor::detectar_editor` | Anúncio velho ou corrompido; o MCP cai no modo headless. Pode apagar `.evengia/editor.json` |
| `arquivo de permissões do MCP inválido (...): ...; usando modo somente leitura` | `mcp::PermissionStore::carregar` | `.evengia/mcp-permissoes.ron` com erro de formato: o MCP fica somente leitura. Corrija o arquivo ou apague-o (arquivo ausente é recriado com o padrão) |
| `voltar no tempo está desligado nesta sessão (modo editor liga)` | `api::Engine::rewind` | O anel só é ligado por padrão no modo Editor (`EngineConfig::voltar_no_tempo`) |
| `memória compartilhada desligada: ...` (aviso) | `api::Engine::write_shm` | Falha ao criar/escrever `.evengia/shm/particles.bin` (arquivo preso por outro processo, disco); a simulação segue sem shm |
| `motor-llm indisponível` | exemplo `motor_llm` | Motor fechado ou `MOTORLLM_ENDERECO` errado; é opcional |
| Áudio: sem dispositivo, o motor cai para a saída nula | `audio::AudioEngine` | Esperado em máquinas sem saída de som; use a saída offline |

| `snapshot '...' incompatível: salvo pela engine ...` | `world::Snapshot` | Save de outra versão da simulação. Não abre nesta engine; o arquivo é preservado |
| `Recusado: ... é pago, e este projeto não tem um teto que o limite` | `mcp::consentimento` | Defina o teto no chat do editor (Gasto) ou com `evengia teto` |
| `placa de vídeo "..." não encontrada; usando a mais potente` | `render::placa` (o runtime para com `--placa '...' não encontrada; disponíveis: ...`) | Corrija `EVENGIA_PLACA` ou `--placa`; os nomes aparecem no menu de opções do jogo |

**`.evengia/` corrompido.** Quase tudo nela é derivado: apagar a pasta e reabrir o projeto recria
`cache/`, `eras/`, `snapshots/`, `replays/`, `shm/` e `cache/indice.ron`
(`Project::rebuild_caches`), e os caches de importação são refeitos sob demanda. Perde-se o que só
existe ali: snapshots e replays gravados, a linha do tempo das eras, regiões em disco do LOD,
permissões e histórico do MCP, conversas do estúdio, saves, jogos exportados e o anúncio do editor. O
teto e o modo autônomo não se perdem: ficam em `%APPDATA%`. Feche editor, runtime e host de scripts
antes (eles seguram `shm/particles.bin`).
