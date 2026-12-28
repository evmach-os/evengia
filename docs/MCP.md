# Servidor MCP da Evengia

O servidor MCP ([Model Context Protocol](https://modelcontextprotocol.io)) deixa o Claude Code
trabalhar dentro de um projeto da Evengia: no terminal (`claude`), em `claude -p` ou ligado ao
editor aberto. Ele é mais um cliente da engine, como o editor e os scripts: tudo passa pela
`api`, cada chamada de ferramenta passa por permissões por grupo, fica presa à pasta do projeto
e entra no histórico marcada como **Claude**; as alterações de cena e de arquivo entram no desfazer com
o autor `claude`. O agente do chat do editor ([IA.md §10](IA.md)) usa as mesmas ferramentas, no próprio
processo, pelas mesmas regras.

Contratos: `docs/CONTRACTS.md` §10 (MCP) e §12 (portas e arquivos).

| Peça | Onde |
| --- | --- |
| Núcleo do servidor (protocolo, transportes, permissões, histórico, sandbox) | crate `mcp` (`crates/mcp/src`) |
| Ferramentas da engine (as operações da `api`) | `crates/mcp/src/engine/` (`EngineToolsProvider`) |
| Ferramentas de arquivo e de consulta do próprio MCP | `crates/mcp/src/tools/` |
| Lógica do executável (ponte com o editor ou engine headless) | `crates/mcp/src/launcher.rs` |
| Executável `evengia-mcp` | crate `cli` (`crates/cli/src/bin/evengia-mcp.rs`, `crates/cli/src/servidor_mcp.rs`) — fica no `cli` porque precisa do render para os prints |
| MCP embutido no editor | `crates/editor/src/claude.rs` |
| Registro no projeto | `templates/projeto/.mcp.json`, `templates/projeto/CLAUDE.md` |

> A verificação ponta a ponta com o Claude Code real (20/12/2026) é da versão 1: as ferramentas novas da versão 2 (§6.12) estão em **beta**, escritas e ainda não executadas.

---

## 1. Visão geral

```text
Claude Code ──stdio──► evengia-mcp ──┬─► editor aberto? ──sim──► ponte stdio ↔ HTTP ──► MCP do editor (127.0.0.1:47961)
 (.mcp.json)                         │                                                  (mesma engine, mesmo desfazer)
                                     └─► não (ou --headless) ──► engine headless no próprio processo
```

- **Com o editor aberto**: o `evengia-mcp` encontra o anúncio `<projeto>/.evengia/editor.json`
  e repassa tudo ao servidor MCP HTTP do editor. As ferramentas agem sobre a engine que o usuário
  está vendo; as alterações entram no desfazer do editor e as confirmações viram um diálogo.
- **Sem editor (modo headless)**: o próprio `evengia-mcp` abre a engine do projeto sem janela
  (sob demanda, aquecida em segundo plano) com render headless para os prints.

| Módulo | Arquivo | Papel |
| --- | --- | --- |
| `launcher` | `crates/mcp/src/launcher.rs` | Acha o projeto, decide entre ponte e modo headless, sobe o HTTP; `EngineHeadless` abre a engine |
| `McpServer` | `crates/mcp/src/server.rs` | JSON-RPC, sessões, registro de ferramentas, permissões, histórico |
| stdio | `crates/mcp/src/stdio.rs` | Uma mensagem JSON por linha no stdin/stdout |
| HTTP | `crates/mcp/src/http.rs` | Streamable HTTP em `POST/GET/DELETE /mcp`, só em 127.0.0.1 |
| `editor` | `crates/mcp/src/editor.rs` | Lê/escreve `<projeto>/.evengia/editor.json` |
| `bridge` | `crates/mcp/src/bridge.rs` | Ponte stdio ↔ HTTP; assume o modo headless se o editor fechar |
| `permissions` | `crates/mcp/src/permissions.rs` | `permitir`/`confirmar`/`bloquear` por grupo, somente leitura |
| `history` | `crates/mcp/src/history.rs` | Uma entrada por chamada, em memória e em `.evengia/mcp-historico.log` |
| `consentimento` | `crates/mcp/src/consentimento.rs` | Modo autônomo, teto e livro de gastos do projeto, fora da pasta dele |
| `tarefas` | `crates/mcp/src/tarefas.rs` | Tarefas longas (gerar, Blender, exportar, roteiro) |
| `desfazer` | `crates/mcp/src/desfazer.rs` | Edições de arquivo na mesma ordem das de cena |
| `jogo` | `crates/mcp/src/jogo.rs` | O `evengia-runtime` aberto e comandado pelo canal de controle |
| `catalogo` | `crates/mcp/src/catalogo.rs` | As ferramentas em processo, para o estúdio |
| `sandbox`, `glob` | `crates/mcp/src/sandbox.rs`, `glob.rs` | Nada é lido ou escrito fora da pasta do projeto |
| `engine` | `crates/mcp/src/engine/*.rs` | Ferramentas de Leitura, Visão, Modelagem, Cena, Jogo, Execução, Validação, IA e projeto |
| `validacao`, `fase` | `crates/mcp/src/validacao.rs`, `fase.rs` | Validação de esquema dos arquivos e scripts; rodar uma fase em headless |

---

## 2. O executável `evengia-mcp`

### 2.1 Compilar e rodar

```powershell
cargo build -p cli --release --bin evengia-mcp
# resultado: target\release\evengia-mcp.exe

# rodar direto do repositório
cargo run -p cli --release --bin evengia-mcp -- --projeto D:\meus_jogos\vale_da_lama
```

O `.mcp.json` do modelo de projeto chama o comando `evengia-mcp` pelo nome: ponha a pasta do
executável no `PATH` ou use o caminho completo no `.mcp.json` (§5). O editor procura o
`evengia-mcp` ao lado do próprio executável e depois no `PATH`
(`crates/editor/src/ferramentas/deteccao.rs`).

### 2.2 Flags

Definidas em `ArgsMcp` (`crates/cli/src/servidor_mcp.rs`):

| Flag | Valor | Efeito |
| --- | --- | --- |
| `--projeto <PASTA>` | pasta | Pasta do projeto. Sem ela, procura `projeto.evengia.ron` subindo a partir da pasta atual; se não achar, usa a pasta atual. Pasta informada que não existe é erro. |
| `--http [ENDEREÇO]` | `SocketAddr`, opcional | Sobe o servidor Streamable HTTP em vez do stdio (modo headless). Sem valor, `127.0.0.1:47961`. Só aceita 127.0.0.1 (porta 0 escolhe uma livre). Roda até Ctrl+C. |
| `--anunciar` | — | Só com `--http`: publica `<projeto>/.evengia/editor.json` com o endereço e o PID deste processo, para um `evengia-mcp` em stdio fazer a ponte com ele. Apagado ao sair com Ctrl+C. |
| `--editor` | — | Atende pelo editor aberto, seja qual for o projeto. Sem editor, a lista de ferramentas é a mesma, e as chamadas pedem para abri-lo (só `guia` responde). |
| `--perfil <PERFIS>` | nomes | Ferramentas na lista do cliente (§5.2). |
| `--headless` | — | Ignora o editor aberto e atende no próprio processo. |
| `--cena <CENA>` | caminho relativo | Cena aberta pela engine headless (padrão: a cena inicial do manifesto). |
| `--sem-render` | — | Sem render: as ferramentas de print respondem que não há capturador. |
| `--version`, `--help` | — | Gerados pelo `clap`. |

### 2.3 Variáveis de ambiente

| Variável | Uso |
| --- | --- |
| `EVENGIA_LOG` (ou `RUST_LOG`) | Filtro de log do terminal (padrão `info`; ex.: `debug`). Os logs vão **só** para o stderr; o stdout fica reservado ao protocolo. Uma cópia vai para o buffer de logs da engine, lido pela ferramenta `logs_ler` (`crates/cli/src/logs.rs`). |

### 2.4 Modos de execução

| Comando | Comportamento |
| --- | --- |
| `evengia-mcp --projeto .` | stdio. Se `editor.json` anuncia um editor vivo, faz a ponte com ele; senão, modo headless em stdio. |
| `evengia-mcp --editor` | stdio. Segue o editor aberto por último; é o que fica registrado nos programas de IA (§5.1). |
| `evengia-mcp --projeto . --headless` | stdio, sempre modo headless. |
| `evengia-mcp --projeto . --headless --cena cenas/vale.scene.ron` | Modo headless abrindo outra cena. |
| `evengia-mcp --projeto . --http` | HTTP próprio em `127.0.0.1:47961` (modo headless). |
| `evengia-mcp --projeto . --http 127.0.0.1:0 --anunciar` | HTTP em porta livre e anúncio em `editor.json` (simula um editor aberto). |

### 2.5 A engine no modo headless (`EngineHeadless`)

`crates/mcp/src/launcher.rs`:

- Pasta **sem** `projeto.evengia.ron`: a lista é a mesma, e a engine abre depois de `projeto_criar` sem `pasta`; até lá, as
  ferramentas dela dizem isso.
- Pasta de projeto: registra na hora as ferramentas da engine (`EngineToolsProvider`) e começa a
  abrir a engine em segundo plano (`FonteEngine::sob_demanda` + `aquecer`); a primeira chamada
  espera a abertura terminar. A engine abre em `EngineMode::Headless`; os **scripts C# sobem na primeira
  ferramenta de Execução autorizada** (código do projeto não roda antes disso). Abre com voltar no tempo ligado (120 snapshots, um a cada 30 passos).
- Motor-llm: o `evengia-mcp` usa os modelos escolhidos no projeto e o mesmo livro de gastos do editor.
- `projeto_abrir` troca o projeto atendido sem reiniciar o servidor.
- Prints: o `cli` injeta um capturador por render headless (`crates/cli/src/captura.rs`); com
  `--sem-render`, não há capturador. O primeiro print do modo headless inicializa a GPU.
- Se a engine não abrir (projeto com erro), as ferramentas da engine respondem "a engine não abriu
  neste projeto: …" e as de arquivo continuam disponíveis.

O subcomando `evengia mcp` é o mesmo servidor: aceita as mesmas flags (`Comando::Mcp(ArgsMcp)` em
`crates/cli/src/main.rs`), chama o mesmo `cli::servidor_mcp::executar` e também usa log `info`
por padrão.

---

## 3. Transportes

### 3.1 stdio (o que o Claude Code usa)

- Uma mensagem JSON-RPC por linha no stdin; respostas e notificações no stdout.
- Requisições rodam em paralelo (uma tarefa por chamada); `initialize`, notificações e respostas
  são tratadas na ordem de chegada.
- Ao fechar o stdin, o servidor espera as chamadas em andamento e encerra.

### 3.2 HTTP local (Streamable HTTP)

Endereço padrão `127.0.0.1:47961` (`mcp::http::ENDERECO_PADRAO`), endpoint `/mcp`:

| Método | Uso | Respostas |
| --- | --- | --- |
| `POST /mcp` | Uma mensagem (ou lote, só nas revisões 2025-03-26 e 2024-11-05) | Requisição: JSON, ou SSE quando o cliente só aceita SSE ou pede progresso. Notificação/resposta: `202`. |
| `GET /mcp` | Fluxo SSE das notificações do servidor (um por sessão) | Segundo fluxo na mesma sessão: `409`. |
| `DELETE /mcp` | Encerra a sessão | `204`; depois, a sessão responde `404`. |

Regras (`crates/mcp/src/http.rs`):

- A sessão nasce no `initialize` (cabeçalho `Mcp-Session-Id` na resposta) e precisa vir em toda
  requisição seguinte: sem ela `400`, desconhecida `404`.
- `MCP-Protocol-Version` não suportado ou diferente do negociado: `400`.
- Corpo só `Content-Type: application/json` (`415`); o cliente precisa aceitar
  `application/json` ou `text/event-stream` (`406`). Sem `Accept`, vale os dois.
- `Origin` só ausente ou local (`localhost`, `127.0.0.1`, `[::1]`) e `Host` só local; o resto
  recebe `403` (proteção contra DNS rebinding).
- Corpo de até 64 MiB. Sessões sem uso por 30 min (e sem fluxo aberto) são encerradas.

Teste rápido com `curl` (PowerShell). O corpo vai num arquivo para não depender das regras de
aspas do shell:

```powershell
evengia-mcp --projeto D:\meu_projeto --http 127.0.0.1:47961
# em outro terminal:
'{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"teste","version":"0"}}}' |
  Out-File -Encoding ascii init.json
curl.exe -i -X POST http://127.0.0.1:47961/mcp `
  -H "Content-Type: application/json" -H "Accept: application/json, text/event-stream" `
  --data-binary "@init.json"
# a resposta traz o cabeçalho Mcp-Session-Id, que vai em todas as requisições seguintes
```

### 3.3 Protocolo (resumo)

- JSON-RPC 2.0; revisões suportadas (`crates/mcp/src/protocol.rs`): `2025-11-25`,
  `2025-06-18` (referência), `2025-03-26` e `2024-11-05`. Revisão pedida e suportada é devolvida
  igual; desconhecida recebe a mais nova suportada.
- Métodos: `initialize` (servidor `evengia`, título `Evengia`, capacidades `tools.listChanged` e
  `logging`, instruções para o Claude), `notifications/initialized`, `ping`, `tools/list`
  (paginado por `cursor`/`nextCursor`, 100 por página), `tools/call`, `logging/setLevel`,
  `notifications/cancelled`.
- Do servidor: `notifications/tools/list_changed`, `notifications/message` (logs e aviso de
  mudança de permissões), `notifications/progress` (quando a chamada traz
  `_meta.progressToken`).
- Resultado de ferramenta: `content` com blocos `text` e `image` (base64, `image/png`),
  `isError` e `structuredContent` (a partir de 2025-06-18).
- Erros de protocolo: `-32700` JSON inválido, `-32600` requisição inválida, `-32601` método
  inexistente, `-32602` parâmetros inválidos (inclusive ferramenta desconhecida), `-32603` erro
  interno. Argumentos que não batem com o `inputSchema` voltam como `isError` com a lista dos
  problemas, para o Claude corrigir sozinho.

---

## 4. Editor aberto × engine headless

### 4.1 O anúncio `editor.json`

Quem sobe o MCP HTTP (o editor, ou `evengia-mcp --http --anunciar`) grava
`<projeto>/.evengia/editor.json` com escrita atômica:

```json
{
  "mcp_http": "127.0.0.1:47961",
  "pid": 1234
}
```

Campos extras são ignorados. O arquivo é apagado ao encerrar, se ainda for do mesmo PID.

### 4.2 Como o `evengia-mcp` decide (`detectar_editor`)

1. Lê `editor.json`. Ausente → modo headless.
2. Confere o endereço: qualquer coisa fora de `127.0.0.1` é ignorada (um `editor.json`
   adulterado não desvia o tráfego para a rede).
3. Se houver `pid`, confere se o processo está vivo (no Windows, direto no `kernel32`). Morto →
   modo headless.
4. Tenta conectar na porta por até 800 ms. Não respondeu → modo headless.
5. Respondeu → ponte stdio ↔ HTTP.

### 4.3 A ponte (`bridge.rs`)

- Cada linha do stdin vira um `POST /mcp` no editor; as respostas (JSON ou SSE) e as
  notificações do fluxo `GET /mcp` voltam no stdout.
- Sessão perdida (editor reiniciado, `404`): refaz o `initialize` guardado e repete a mensagem.
- Editor trocando de projeto (`projeto_abrir`): a conexão cai, mas o processo continua vivo. A ponte espera até
  120 s ele voltar, achado pelo PID em `%APPDATA%/Evengia/editores/<pid>.json`, e segue no projeto novo.
- Editor fechado: atende no próprio processo (modo headless), reaplica o `initialize`, avisa o cliente com
  `notifications/message` e `notifications/tools/list_changed`, e continua.
- Editor aberto depois do cliente: assume na próxima chamada, a não ser que o modo headless tenha cena por salvar, jogo
  aberto ou tarefa em curso.
- Uma chamada que pode ter chegado ao editor antes de a conexão cair **não é repetida**: volta um erro que
  manda conferir.
- Sem retomada de fluxo SSE por `Last-Event-ID`; a ponte reabre o `GET` se ele cair.

### 4.4 O MCP dentro do editor

O `evengia-editor` (`crates/editor/src/claude.rs`) sobe o servidor MCP HTTP embutido com
`McpConfig::new(projeto).modo("editor")`:

- registra as ferramentas da engine sobre o `EngineHandle` do editor (`EngineToolsProvider`): o
  Claude mexe no mesmo mundo que o usuário vê, e as alterações entram no mesmo desfazer;
- escuta em `127.0.0.1:<--porta-mcp>` (padrão 47961); se a porta estiver ocupada, usa uma livre e
  a anuncia no `editor.json`;
- confirmações (`ConfirmacaoEditor`): diálogo com **Aprovar**/**Recusar** e a opção "Lembrar:
  permitir sempre o grupo …", que troca o grupo para `permitir` no arquivo de permissões;
- histórico (`HistoricoEditor`): as ações do Claude aparecem num painel do editor.

Flags do editor ligadas ao MCP: `--sem-mcp` (não sobe o servidor) e `--porta-mcp <PORTA>`.

---

## 5. Registro no Claude Code (`.mcp.json`)

O modelo de projeto (`templates/projeto/.mcp.json`) já traz o registro:

```json
{
  "mcpServers": {
    "evengia": {
      "type": "stdio",
      "command": "evengia-mcp",
      "args": ["--projeto", "."]
    }
  }
}
```

- O Claude Code pede uma aprovação única para servidores declarados no `.mcp.json` do projeto
  (`claude mcp list` mostra `evengia` como pendente até lá).
- As ferramentas aparecem no Claude Code como `mcp__evengia__<nome>` (ex.:
  `mcp__evengia__cena_ler`).
- Se o `evengia-mcp` não estiver no `PATH`, troque `command` pelo caminho completo do
  executável (ex.: `D:/evengia/target/release/evengia-mcp.exe`).
- Para mais log, acrescente `"env": { "EVENGIA_LOG": "debug" }` à entrada do servidor.
- O `.mcp.json` é área protegida: o MCP pode lê-lo, mas nunca alterá-lo (§9).

### 5.1 Registro no Claude Code, no Codex e no Grok

Uma vez por programa, e serve para todos os projetos: o servidor registrado (`evengia-mcp --editor`) atende
pelo editor aberto e o acompanha quando ele troca de projeto.

- No editor: **Ferramentas externas → Programas de IA (MCP)**. Mostra quais estão instalados, registra,
  remove, testa a ligação e copia o comando manual.
- No terminal: `evengia mcp registrar claude` (ou `codex`, `grok`), `evengia mcp remover <programa>` e
  `evengia mcp estado --testar`. `--mostrar` só escreve o comando do próprio programa; `--projeto <pasta>`
  prende a um projeto e funciona sem editor; `--http` liga direto no HTTP do editor; `--config <pasta>` usa
  outra pasta de configuração.

| Programa | Arquivo | Variável da pasta | Entrada |
| --- | --- | --- | --- |
| Claude Code | `~/.claude.json` | `CLAUDE_CONFIG_DIR` | `mcpServers.evengia` |
| Codex | `~/.codex/config.toml` | `CODEX_HOME` | `[mcp_servers.evengia]` |
| Grok | `~/.grok/config.toml` | `GROK_HOME` | `[mcp_servers.evengia]` |

Só a entrada da Evengia muda (`mcp::registro`); o anterior fica ao lado, em `<arquivo>.evengia-<instante>.bak` (as
cinco últimas). No Codex e no Grok entram também os prazos `startup_timeout_sec = 60` e
`tool_timeout_sec = 900`, se não houver outros: o padrão do Codex é de 10 e 60 s, pouco para as ferramentas que esperam uma
tarefa. Uma sessão já aberta precisa ser reiniciada.

O que muda conforme o cliente (testado em `crates/mcp/tests/conformidade.rs`):

- Texto acima de 45 mil bytes (18 mil no Grok, que corta em 20 mil) sai cortado, com aviso.
- Imagens saem com até 1568 px no maior lado; acima de 700 KB viram JPEG. `recorte` mostra uma parte inteira.
- Resultado com imagem não leva `structuredContent`, porque há cliente que só mostraria ele; os dados vão num
  bloco de texto.
- Argumento em texto onde o esquema pede lista, objeto ou número é lido como JSON.
- Um exemplo que funciona vai na mensagem de argumento inválido, em `guia` e, nas ferramentas que recebem um
  objeto livre, no esquema (`examples`).

### 5.2 Perfis de ferramentas

A lista inteira ocupa contexto do modelo. Um perfil leva só as do trabalho em curso; as outras continuam ao
alcance por `ferramenta_usar`, com as permissões delas, e `guia` com `topico: "ferramentas"` mostra todas.

| Perfil | O que leva |
| --- | --- |
| `essencial` | projeto, arquivos, cena, jogar, conferir e exportar |
| `cena` | essencial, mais cenário, luzes, câmeras, materiais, geradores e prefabs |
| `jogo` | essencial, mais regras, telas, execução, roteiros, medidas e testes |
| `assets` | essencial, mais gerar e importar, Blender e som |
| `tudo` | todas (padrão) |

O tamanho da lista de cada perfil tem teto num teste (`lista_de_cada_perfil_cabe_no_contexto`): 30 KB no `essencial`, 50 KB
no `jogo` e no `assets`, 64 KB no `cena` e 125 KB no `tudo`. Limites publicados pelos programas, conferidos em
`conformidade.rs`: no Claude Code, nome completo de até 128 caracteres, `anyOf`, `oneOf` e `allOf` fora da raiz do esquema e
resultado de até 50 mil caracteres; no Codex, só os primeiros 512 caracteres das instruções são garantidos; no Grok,
resultado de até 20 mil bytes.

Escolha com `--perfil cena,jogo` no `evengia-mcp`, `?perfil=cena` no endereço HTTP, ou no registro (`evengia mcp
registrar codex --perfil essencial`). O registro usa `essencial` no Codex, que põe a lista inteira no contexto, e `tudo`
no Claude Code e no Grok, que buscam as ferramentas quando precisam.

---

## 6. Ferramentas

### 6.1 Como uma chamada é tratada

Cada ferramenta é um `ToolDef` (`crates/mcp/src/tool.rs`) com nome único, grupo de permissão,
título, descrição (enviada ao Claude com "Grupo de permissão: …" no fim), `inputSchema`,
anotações (`readOnlyHint`, `destructiveHint`, `idempotentHint`, `openWorldHint`) e uma permissão
mínima própria opcional. Ordem de uma chamada `tools/call` (`McpServer::chamar`):

1. Procura a ferramenta (desconhecida → erro `-32602`).
2. Avalia a permissão (§7): bloqueada → recusa.
3. Valida os argumentos (antes de incomodar o usuário) contra o `inputSchema` (subconjunto de JSON Schema: `type`, `enum`,
   `const`, `properties`, `required`, `additionalProperties`, `items`, `minItems`, `maxItems`,
   `minLength`, `maxLength`, `minimum`, `maximum`, `exclusiveMinimum`, `exclusiveMaximum`,
   `allOf`, `anyOf`, `oneOf`). Os esquemas das ferramentas recusam campos extras.
4. Se a permissão é "confirmar", pede ao `ConfirmHandler`.
5. Executa o manipulador (pode mandar log e progresso).
6. Registra no histórico (sucesso, erro ou recusado) e responde.

Convenções das ferramentas da engine (`crates/mcp/src/engine/util.rs`):

- Vetores 3D como `[x, y, z]` (ou `{"x":..,"y":..,"z":..}`); metros, Y para cima.
- Ferramentas que criam ou posicionam algo aceitam `posicao` (`[x, y, z]`), `rotacao_graus`
  (Euler XYZ em graus) e `escala` (número ou `[x, y, z]`). Na tabela abaixo: "+ transformação".
- As de Modelagem também aceitam `id` (sem `/`; ausente = gerado), `nome`, `tags` e, para o que
  assenta no chão, `no_chao` (etiqueta `no_chao`, padrão `true`). Na tabela: "+ comuns".
- Alterações de cena viram operações `SceneOp` aplicadas com `Author::Claude` num passo de
  desfazer; a resposta diz quantas entradas o histórico de edição tem e lembra de `cena_salvar`.
  A cena autoral só é gravada no arquivo com `cena_salvar`.
- Erros de permissão da própria `api` (caminho recusado pela engine) viram recusa.
- **Regra de crescimento** (`crates/mcp/src/engine/mod.rs`): toda operação nova da `api` ganha a
  sua ferramenta no grupo certo, na mesma fase em que é criada.

### 6.2 Grupos e permissões padrão

Grupos em `ToolGroup` (`crates/mcp/src/tool.rs`); a chave é a usada no arquivo de permissões.

| Grupo | Chave | Para quê | Padrão | Ferramentas |
| --- | --- | --- | --- | --- |
| Leitura | `leitura` | Consultar estado, entidades, cena, logs, tarefas, licenças | `permitir` | 26 |
| Visão | `visao` | Prints e imagens | `permitir` | 3 |
| Modelagem | `modelagem` | Gerar, importar e editar formas, materiais, modelos e corpos | `permitir` | 14 |
| Cena | `cena` | Montar e alterar a cena (compositor) | `permitir` | 21 |
| Jogo | `jogo` | Regras de jogo, variáveis, objetivos | `permitir` | 8 |
| Código e arquivos | `codigo` | Criar, ler e editar arquivos do projeto | `permitir` | 5 |
| Execução | `execucao` | Rodar e controlar a simulação e o jogo | **`confirmar`** | 18 |
| Validação | `validacao` | Build, formatação, lint e validação de esquema | `permitir` | 4 |
| IA e projeto | `ia_projeto` | Gerar assets, exportar, construção por IA, eras e projeto | **`confirmar`** | 18 (12 sem a feature `ia`) |

Atenção: com os padrões, as ferramentas de **Execução** e de **IA e projeto** pedem
confirmação. No editor isso é um diálogo; sem editor (modo headless, `claude -p`) elas são
recusadas até o usuário liberar o grupo ou usar `sem_editor: permitir` (§7). As que agem fora da pasta
do projeto pedem confirmação sempre.

### 6.3 Leitura

Todas somente leitura.

| Ferramenta | O que faz | Parâmetros |
| --- | --- | --- |
| `guia` | O fluxo de criação de um jogo, as convenções e as referências (formatos, manual e SDK de C#) | `topico` (`formatos 4.4`, `manual 9`, `csharp Physics`), `busca` |
| `engine_info` | Versão da engine e da API, projeto e cena abertos, dimensão (2D/3D), modo (`editor`/`headless`), capacidades (screenshot, rewind, scripts…), cenas do projeto e estado da simulação | — |
| `projeto_info` | Manifesto (nome, versão da engine, cena inicial, configurações), cenas, prefabs e dependências externas | — |
| `cena_ler` | Caminho, nome, dimensão e entidades da cena autoral aberta e, opcionalmente, o RON completo | `incluir_texto` (padrão true), `max_caracteres` (padrão 60000) |
| `entidades_listar` | Entidades do mundo vivo (id, nome, tipo, posição, viva, etiquetas) | `tipo` (`body`, `player`, `npc`, `asset`, `generator`, `sdf`, `prefab`, `camera`, `source`, `light`, `trigger`, `spawn`, `marker`, `paint`…), `tag`, `limite` (padrão 300) |
| `superficie_em` | Primeira superfície de cima para baixo num ponto: `achou`, `ponto`, `normal`, `entidade` (vazio = terreno ou material solto) e `material`. Nada embaixo: `achou: false` | **`x`**, **`z`**, `de_altura` (200), `ignorar` (ids) |
| `entidade_inspecionar` | Transformação, vida, etiquetas, propriedades de jogo, grupo e a definição na cena (kind) | **`id`** |
| `corpo_inspecionar` | Ossos, músculos (ativação, tensão), ângulos, centro de massa, apoio, dor e temperatura de um corpo articulado | **`id`** |
| `particulas_ler` | Partículas numa caixa (ou todas): resumo por material e lista com posição, material, temperatura e umidade | `min`, `max` (`[x,y,z]`), `limite` (padrão 50; 0 = só o resumo) |
| `material_inspecionar` | Parâmetros físicos, térmicos e visuais de um material; sem `nome`, lista os materiais | `nome` |
| `simulacao_estado` | Tocando/pausada, passo, tempo, velocidade, partículas, restrições, corpos, hash, hora do dia e métricas | — |
| `logs_ler` | Últimas linhas de log da engine | `max` (padrão 100), `nivel` (`trace`…`error`, padrão `info`) |
| `historico_edicao` | Passos do desfazer da cena, com autor (`user`, `claude`, `script`, `ai-builder`), descrição e se foi desfeito | `limite` (padrão 30) |
| `cameras_listar` | Câmeras (id, nome, modo, campo de visão) e qual está ativa | — |
| `jogo_estado` | Variáveis, objetivos, resultado da partida, diálogo ativo, música e inventário, no mundo deste servidor. Com o jogo aberto por `jogo_abrir`, `jogo_aberto` traz a situação dele, com `resultado` (`vitoria`, `derrota`, `nenhum`) | `inventario_de` |
| `jogo_avaliar` | Avalia uma expressão da linguagem de condições no mundo vivo (`alive("npc1")`, `var("chaves") >= 2`…) | **`expressao`** |
| `snapshots_listar` | Snapshots nomeados, checkpoints em memória e passos disponíveis para voltar no tempo | — |
| `scripts_estado` | O que o host de scripts C# reportou (estado, scripts, diagnósticos). No modo headless o host só sobe na primeira ferramenta de Execução: antes disso, use `scripts_validar` | — |
| `eras_linha_do_tempo` | Eras gravadas (nome, passo, anos, ano e dia), para `eras_abrir` | — |
| `jogo_pronto` | Inimigo que patrulha, vê, persegue e ataca; aliado que defende um posto; porta que abre e fecha; `musica` de cada momento, da exploração à luta; `contador` embaixo da vida. Monta os elementos `Som`, `Arma`, `Combatente`, `Inimigo` e `Interacao` com os números dos modelos | — |
| `kit_listar` | Peças prontas de `templates/kit/`: nomes por categoria e, com `categoria`, as descrições e as medidas; com `fotos`, também a folha de fotos. Entram na cena por `modelo_colocar` com `modelo: "kit:<nome>"`, copiadas para `assets/kit/` com a procedência; a exportação deixa de fora as que nenhum arquivo do jogo cita | — |
| `mcp_permissoes` | Permissões atuais: arquivo, somente leitura, política sem editor, cada grupo e as ferramentas que pedem confirmação ou estão bloqueadas (com o motivo) | — |
| `mcp_historico` | Últimas ações do Claude nesta execução do servidor | `limite` (1..200, padrão 20) |

### 6.4 Visão

| Ferramenta | O que faz | Parâmetros |
| --- | --- | --- |
| `print` | Renderiza e devolve um PNG | `camera` (vazio = ativa; `"editor"` = viewport do editor; `"head:<entidade>"` = olhos de um corpo; ou o id de uma câmera), `largura` (16..4096, padrão 960), `altura` (16..4096, padrão 540), `visualizacao` (`temperatura`/`temperature`, `umidade`/`moisture`, `tensao`/`tension`, `vento`/`wind`, `lod`; vazio = normal) |
| `print_sequencia` | Vários prints seguidos, avançando o mundo vivo entre eles (queda, chuva, fogo, marcha); a cena autoral não muda | os de `print` + `quadros` (2..8, padrão 4), `passos_entre` (0..600, padrão 15 = 0,25 s) |

Sem capturador de tela (`--sem-render`, ou sessão sem render) a engine responde "esta sessão
não tem capturador de tela (sem render): abra pelo editor ou pelo runtime".

### 6.5 Modelagem

Todas criam entidades na cena autoral com desfazer (`sdf_editar` altera uma existente).

| Ferramenta | O que faz | Parâmetros |
| --- | --- | --- |
| `sdf_criar` | Forma por campo de distância preenchida de partículas. `forma` é a árvore SDF em JSON: primitivas `Esfera`, `Caixa`, `Cilindro`, `Capsula`, `Elipsoide`, `Toro`, `Plano`; operações `Uniao`, `Intersecao`, `UniaoSuave`, `Subtracao`, `Transformada` | **`forma`**, **`material`** + comuns + transformação |
| `sdf_editar` | Troca a árvore SDF e/ou o material de uma forma existente | **`id`**, `forma`, `material` |
| `terreno_gerar` | Terreno procedural (mapa de alturas + camadas de solo em partículas na `regiao_ativa`) | `tamanho` (`[x, z]`, padrão 64×64), `escala_altura` (2), `resolucao` (0,5), `seed`, `frequencia` (0,04), `oitavas`, `cristas` (0,2), `distorcao`, `rocha` (pedra), `solo` (terra), `espessura_solo` (0,5), `regiao_ativa`, `espacamento_solo` (0,2), `params` + comuns + transformação |
| `arvore_gerar` | Árvore procedural (tronco, galhos e folhas com casca/cerne) | `especie` (`Carvalho`, `Pinheiro`, `Betula`), `idade_anos` (10), `seed`, `folhas` (true), `params` + comuns + transformação |
| `rocha_gerar` | Rocha facetada e rugosa de partículas ligadas, que pode rachar | `tamanho` (`[1, 0,8, 1]`), `rugosidade` (0,3), `material` (pedra), `seed`, `params` + comuns + transformação |
| `corpo_gerar` | Corpo articulado (esqueleto, músculos Hill, carne) do gerador de corpos | `especie` (`humanoide`, `quadrupede`, `criatura`, `verme`), `altura`, `massa`, `idade`, `controlador` (padrão `equilibrio`; também `marcha[:padrão[:velocidade]]`, `jogador`, `animacao:<clipe>`, `ia:<...>`, `externo`, `nenhum`), `def` (definição completa ou caminho `*.body.ron`/`*.mhm`/`*.osim`) + comuns + transformação |
| `gerador_criar` | Qualquer gerador pelo tipo: `plano`, `caixa_estatica`, `mapa_alturas`, `bloco`, `agua`, `terreno`, `arvore`, `arvore_cenario` (só desenho e colisor no tronco: não corta nem queima; aceita também `Coqueiro`; os arbustos valem nas duas), `mata` (muitas delas por área e semente, com sub-bosque opcional), `agua_cenario` (só a superfície, sem partículas), `rocha`, `sdf`, `spec`, `arquivo` | **`tipo`**, `params` + comuns + transformação |
| `som_sintetizar` | Cria um WAV por síntese da engine | `nome`*, `partitura`* ([FORMATOS.md §19](FORMATOS.md#19-partitura-som-e-música-por-síntese)), `sobrescrever` |
| `som_conferir` | Descreve um WAV ou OGG em números e em imagem | `caminho`*, `emenda` |
| `modelo_importar` | Põe na cena, como partículas ou corpo simulado, um arquivo do projeto (um `Modelo` com malha entra por `cena_aplicar_ops`): glTF/GLB, `*.asset.ron`, `*.evpart` (asset de partículas) ou `*.mhm`, `*.osim`, `*.body.ron` (corpo). Materiais `mb:*` perdem o prefixo | **`caminho`**, `materiais` (troca de nomes), `controlador` + comuns + transformação |
| `mundo_gerar` | Gera um mundo inteiro (relevo, rios, lagos, estradas, vilas, vegetação) numa cena nova, salva e abre | **`caminho`**, `seed`, `tamanho_m` (1000), `params`, `sobrescrever` (false) |

### 6.6 Cena

| Ferramenta | O que faz | Parâmetros |
| --- | --- | --- |
| `modelo_colocar` | Põe um modelo com malha, colisor e animação, ou uma forma pronta, com a base na posição | `modelo`*, `posicao`, `tamanho`, `altura`, `giro_graus`, `fisica`, `material`, `cor`, `visuais`, `personagem`, `veiculo`, `animacao`, `juntas`, `id`, `nome`, `tags` |
| `sprite_colocar` | Põe uma imagem, parada ou com folha de quadros | `imagem`*, `tamanho`, `folha`, `animacoes`, `inicial`, `cor`, `camada`, `voltado`, `fisica`, `personagem`, + transformação |
| `emissor_criar` | Efeito só visual (fumaça, faíscas) | `taxa`, `rajada`, `duracao`, `vida`, `velocidade`, `cone`, `tamanho`, `cor_inicio`, `cor_fim`, `gravidade`, `aditivo`, + transformação |
| `cena_aplicar_ops` | Aplica operações do compositor (`world::SceneOp` em JSON: `AdicionarEntidade`, `RemoverEntidade`, `Transformar`, `DefinirPropriedade`, `ColocarPrefab`, `PintarMaterial`, `DefinirAmbiente`, `Camera`, `Fonte`, `Jogo`, `Renomear`, `Lote`) | **`ops`**, `passo_unico` (padrão true: desfaz tudo junto e, se uma falhar, nenhuma fica) |
| `prefab_colocar` | Instância de prefab (`prefabs/casa.prefab.ron` ou nome na biblioteca) com parâmetros | **`caminho`**, `id`, `nome`, `params` + transformação |
| `entidade_mover` | Posiciona, gira e/ou escala; na cena autoral vira `Transformar` com desfazer; em prefab ou criada em jogo, só no mundo vivo | **`id`** + transformação |
| `entidade_remover` | Apaga da cena autoral (com desfazer) e do mundo vivo | **`id`** |
| `entidade_propriedade` | Define ou apaga (sem `valor`) uma propriedade por caminho: da entidade (`kind.params.altura`, `kind.material`, `transform.translation.y`, `nome`, `tags`) ou, sem `id`, da cena (`nome`, `seed`, `sim.dt`, `ambiente.hora_inicial`, `variaveis.ouro`) | `id`, **`caminho`**, `valor` |
| `entidade_renomear` | Troca o nome e/ou o id (referências de câmera acompanham) | **`id`**, `nome`, `novo_id` |
| `material_pintar` | Troca o material do terreno e das partículas sólidas numa região | **`material`**, **`regiao`** (`{"caixa": {"min", "max"}}` ou `{"esfera": {"centro", "raio"}}`), `apenas`, `id` + transformação |
| `ambiente_definir` | Ajusta o ambiente (só os campos dados) | `hora_inicial`, `dia_do_ano`, `clima` (`Temperado`, `Tropical`, `Arido`, `Frio`, `Polar`), `temperatura_media`, `amplitude_diaria`, `amplitude_sazonal`, `umidade_base`, `latitude`, `aceleracao_tempo`, `vento` |
| `fonte_criar` | Fonte de clima: `chuva`, `nuvem`, `nascente`, `vento`, `ignicao`, `temperatura` | **`tipo`**, `id`, `umidade`, `altitude`, `area`, `taxa`, `deriva`, `material`, `velocidade`, `direcao`, `rajada`, `temperatura`, `raio`, `instante`, `pos` + transformação |
| `luz_criar` | Luz `Sol`, `Ponto`, `Holofote` ou `Ambiente` | `id`, `nome`, `tipo`, `cor`, `intensidade` (1), `alcance` (10), `angulo_deg` (45), `sombras`, `acompanha_sol` + transformação |
| `camera_definir` | Cria ou atualiza uma câmera a partir do modo em JSON (`Free`, `Orbit`, `ThirdPerson`, `FixedLookAt`, `Head`, `Rail`, `Side2D`, `Top2D`) | **`id`**, **`modo`**, `nome`, `fov_deg` (padrão 60), `ativar` |
| `camera_ativar` | Ativa no mundo vivo (corte ou transição) e, com `na_cena`, como câmera inicial da cena | **`id`**, `transicao_s`, `na_cena` |
| `marcador_criar` | Marcador de jogo (`spawn`, `checkpoint`, `gatilho`, ponto de interesse) | **`tipo`**, `id`, `nome`, `props`, `tags` + transformação |
| `cena_nova` | Cria um arquivo de cena (com câmera e sol, e chão se pedido), salva e abre | **`caminho`**, `nome`, `dim` (`3d`/`2d`), `chao` (false), `sobrescrever` |
| `cena_salvar` | Grava a cena autoral no arquivo atual ou num caminho novo `*.scene.ron` | `caminho` |
| `cena_carregar` | Abre outra cena num mundo novo; com caminho vazio, refaz o mundo vivo a partir da cena autoral (o "parar" do editor) | **`caminho`** |
| `desfazer` | Desfaz o último passo, de cena (autoral e mundo vivo) ou de arquivo; por padrão só se for do Claude | `apenas_claude` (padrão true), `forcar` (desfaz um arquivo que mudou depois; padrão false) |
| `refazer` | Refaz o último passo desfeito, de cena ou de arquivo | — |
| `snapshot_salvar` | Grava o mundo vivo em `.evengia/snapshots/<nome>.evsnap` | **`nome`** |
| `snapshot_carregar` | Volta o mundo vivo a um snapshot (a cena autoral não muda) | **`nome`** |

### 6.7 Jogo

| Ferramenta | O que faz | Parâmetros |
| --- | --- | --- |
| `jogo_op` | Operação na seção de jogo (`game::GameOp` em JSON: `Adicionar`, `Remover`, `Substituir`, `DefinirVariavel`, `DefinirInventario`, `DefinirJogador`, `DefinirMusica`, `DefinirRespawn`, `Lote`, `AddTrigger`, `AddRule`) | **`op`** |
| `jogo_gatilho` | Gatilho em caixa (`trigger.enter`/`trigger.exit`; vira região para as condições) | **`id`**, **`centro`**, **`meias`**, `etiqueta` |
| `jogo_regra` | Regra "quando → então" | **`id`**, **`quando`** (condição), `entao` (efeitos em JSON: `DefinirVar`, `SomarVar`, `Evento`, `IniciarDialogo`, `IniciarRoteiro`, `DarItem`… ou operações de cena), `uma_vez` (true) |
| `jogo_elemento` | Acrescenta ou troca um elemento: `Gatilho`, `Spawn`, `Checkpoint`, `Objetivo`, `Vitoria`, `Derrota`, `Roteiro`, `Maquina`, `Interacao`, `Dialogo`, `Regra`, `Item`, `RegraMusica`, `Movimento`, `AcaoExtra` | **`tipo`**, **`elemento`**, `substituir` |
| `jogo_elemento_remover` | Remove um elemento pelo tipo e id | **`tipo`**, **`id`** |
| `jogo_variavel` | Define ou apaga uma variável: com `inicial` (padrão), na cena com desfazer; senão, só no mundo vivo | **`nome`**, `valor`, `inicial` |
| `jogo_evento` | Dispara um evento de jogo no mundo vivo (`porta_aberta` vira `game.porta_aberta`); entra no replay | **`tipo`**, `origem`, `alvo`, `dados` |
| `ui_escrever` | Grava `ui/*.ui.ron` depois de validar; com erros não grava (a menos que `forcar`) e devolve diagnósticos com linha e coluna | **`caminho`**, **`conteudo`**, `forcar` |

### 6.8 Código e arquivos

Caminhos relativos ao projeto, com `/`, resolvidos pela sandbox (§9).

| Ferramenta | O que faz | Parâmetros |
| --- | --- | --- |
| `arquivo_listar` (somente leitura) | Lista arquivos com tamanho; pula `.evengia`, `bin`, `obj`, `.git` e `.vs` | `caminho` (`"."`), `padrao` (glob: sem `/` compara o nome, `*.cs`; com `/` o caminho relativo, `scripts/**/*.cs`; `{a,b}`, `?`, `[a-z]`, `[!x]`, `**`; no Windows ignora maiúsculas), `recursivo` (true), `limite` (1..5000, padrão 500) |
| `arquivo_ler` (somente leitura) | Texto UTF-8 com faixa de linhas (até 2000 sem faixa; limite de 20 MiB); `png`, `jpg`, `gif`, `webp` (até 10 MiB) voltam como imagem; binário é recusado | **`caminho`**, `linha_inicial`, `linha_final` |
| `arquivo_escrever` (destrutiva) | Cria ou sobrescreve com escrita atômica (temporário + troca) | **`caminho`**, **`conteudo`**, `criar_pastas` (true), `sobrescrever` (true) |
| `arquivo_editar` (destrutiva) | Troca um trecho exato (único, a não ser com `substituir_todas`); preserva CRLF e BOM | **`caminho`**, **`antigo`**, **`novo`**, `substituir_todas` (false) |
| `arquivo_remover` (destrutiva) | Remove arquivo, link (nunca o destino) ou pasta vazia; nunca a pasta do projeto. **Pede confirmação por padrão**, mesmo com o grupo liberado | **`caminho`**, `recursivo` (false) |

### 6.9 Execução

| Ferramenta | O que faz | Parâmetros |
| --- | --- | --- |
| `sim_tocar` | Começa a simulação em tempo real × velocidade | — |
| `sim_pausar` | Pausa | — |
| `sim_passo` | Avança passos fixos (60 = 1 s a 60 Hz), mesmo pausada | `passos` (1..36000, padrão 1) |
| `sim_voltar` | Volta alguns passos (restaura o snapshot automático mais próximo e simula de novo com as mesmas entradas); precisa do voltar no tempo ligado | **`passos`** |
| `sim_velocidade` | Multiplicador de tempo (0 < v ≤ 1000; 1 = tempo real) | **`velocidade`** |
| `fase_rodar_headless` (somente leitura) | Roda uma cena numa engine separada, sem janela, com ações agendadas; devolve resultado (jogando/venceu/perdeu), objetivos, métricas e eventos. Não mexe no mundo aberto; salve a cena antes | `cena` (padrão: a aberta), `segundos` (padrão 10, até 3600), `seed`, `acoes` (`[{segundo, entidade, acao, valor, eixo}]`), `max_eventos` (100) |
| `personagem_acao` | Ação do mapeamento de controles a uma entidade (`andar` com eixo, `pular`, `interagir`, `mirar`, `virar`, `parar`, `animar`…) | **`entidade`**, **`acao`**, `valor` (padrão 1), `eixo`, `params`, `passos_depois` |
| `jogo_interagir` | Interação de um ator (abrir porta, pegar item, falar); sem `interacao`, lista as que estão ao alcance | **`ator`**, `interacao`, `alvo` |
| `dialogo_responder` | Escolhe a opção do diálogo ativo (a partir de 0) ou pula a fala | `opcao` |
| `jogo_respawn` | Volta o jogador ao último checkpoint | — |
| `entidade_despawn` | Tira uma entidade (e filhos) do mundo vivo, como uma morte; a cena autoral não muda | **`id`** |
| `musculos_definir` | Ativações (0..1) dos músculos de um corpo, na ordem de `corpo_inspecionar` | **`id`**, **`ativacoes`** |
| `replay_gravar` | Começa ou termina a gravação de um replay determinístico (`.evengia/replays/` por padrão) | **`acao`** (`iniciar`/`parar`), `caminho` |
| `replay_reproduzir` | Reproduz um replay no mundo vivo e confere os hashes (idêntico ou onde divergiu) | **`caminho`** |

### 6.10 Validação

| Ferramenta | O que faz | Parâmetros |
| --- | --- | --- |
| `projeto_validar` (somente leitura) | Valida o esquema de todos os RON do projeto (cenas, prefabs, materiais, compostos, regras, UI, corpos, geradores, SDF, assets, música) e o manifesto; cada problema como `arquivo:linha:coluna: erro[código]: mensagem` | `caminhos` (só esses), `scripts` (também compila os C#; padrão false) |
| `scripts_validar` (somente leitura) | Compila `scripts/` com o host Roslyn (`evengia-scripthost --check`, sem a engine) e devolve erros e avisos com arquivo, linha e coluna | — |
| `scripts_formatar` | `dotnet format` no `.csproj` do projeto: confere (`--verify-no-changes`) ou aplica | `aplicar` (false) |
| `jogo_analisar` (somente leitura) | Análise estática das regras: objetivos bloqueados e ordem possível, ciclos, vitória/derrota alcançáveis, referências quebradas | — |

A validação está em `crates/mcp/src/validacao.rs`, a mesma usada pelo `evengia validar`.

### 6.11 IA e projeto

| Ferramenta | O que faz | Parâmetros |
| --- | --- | --- |
| `projeto_empacotar` | Gera um `*.evpack` (zip determinístico sem `.evengia/`, caches, `bin/`, `obj/` e temporários); padrão `.evengia/pacotes/<nome>.evpack` | `saida` |
| `eras_avancar` | Avança o mundo agregado (clima, vegetação, populações, culturas) por anos; com `snapshot`, grava um snapshot nomeado e a era na linha do tempo | **`anos`** (> 0), `snapshot` |
| `eras_abrir` | Abre o mundo no ponto de uma era (ver `eras_linha_do_tempo`) | **`nome`** |

A feature `ia` (ligada no build padrão do `mcp`, do `cli` e do editor) traz também as de teste e construção
(`crates/mcp/src/engine/ia.rs`; ver `docs/IA.md` §14):

| Ferramenta | O que faz | Parâmetros |
| --- | --- | --- |
| `ia_rascunho_fase` (somente leitura) | Transforma um pedido em texto num rascunho de fase (lista numerada de mudanças propostas: operações do compositor e de regras de jogo), sem aplicar nada. Usa o motor-llm local se estiver aberto, senão o planejador local por regras | **`pedido`**, `backend` (`automatico` ou `regras`; padrão `automatico`) |
| `ia_rascunho_aplicar` | Aplica as mudanças do último rascunho na cena aberta, uma por passo de desfazer, com autor `claude` | `indices` (numeração da lista, a partir de 1; sem eles, todas) |
| `ia_playtest` (somente leitura) | Teste automático da fase: partidas headless em paralelo e o relatório (% de vitórias e derrotas, causas, objetivos, onde travam). Salve a cena antes | `cena` (padrão: a aberta), `partidas` (1..512, padrão 16), `tempo_max_s` (padrão 60), `seed`, `config` (outros campos de `PlaytestConfig`) |
| `experimento_iniciar` | Inicia em segundo plano um experimento longo (`playtest`, `eras`, `neuroevolucao` ou `estrategia`), com resultados em `.evengia/experimentos/<id>/`; devolve o id | **`tipo`**, `config` |
| `experimento_estado` (somente leitura) | Progresso de um experimento ou, sem `id`, a lista de todos | `id`, `esperar_s` (0..600), `resultado` |
| `experimento_parar` | Cancela um experimento em andamento (o que já foi gravado fica) | **`id`** |

O rascunho aplicado pelo MCP entra no desfazer com autor `claude`; o autor `ai-builder` é o da
construção pela aba "Construção por IA" do editor (`agents::builder::aplicar`).

### 6.12 Ferramentas da versão 2 (beta)

**Projeto e materiais**

| Ferramenta | Grupo | O que faz | Parâmetros |
| --- | --- | --- | --- |
| `modelos_de_jogo` | Leitura | Modelos de jogo prontos; com `nome`, o `ROTEIRO.md` dele | `nome` |
| `projeto_criar` | IA e projeto | Numa pasta ainda sem projeto, cria nela ou numa subpasta nova (`pasta`) **sem confirmação** e sem trocar arquivo (§7.3.1). Com projeto aberto, confirma: sem `pasta`, copia um modelo para dentro dele (com desfazer); com `pasta`, cria outro | **`nome`**, `modelo` (vazio = básico), `pasta`, `sobrescrever` |
| `projeto_abrir` | IA e projeto | Troca o projeto do servidor (e do editor). Permissões, modo autônomo e teto passam a ser os do outro. **Sempre confirma** | **`pasta`** |
| `material_criar` | Modelagem | Grava `materiais/<nome>.material.ron` a partir de outro | **`nome`**, `base` (padrão pedra), `mudancas` |
| `visual_criar` | Modelagem | Grava `assets/<nome>.visual.ron` ([FORMATOS §16](FORMATOS.md#16-aparência-de-modelos-visualron)) | **`nome`** e os campos do formato |
| `prefab_criar` | Cena | Grava um prefab a partir de entidades da cena ou de uma definição | **`nome`**, `descricao`, `categoria`, `entidades` ou `definicao` |
| `asset_importar` | Modelagem | Copia modelo, PNG ou som para `assets/` ou `audio/` e registra a procedência. Origem fora do projeto **sempre confirma** | **`origem`**, `nome`, `licenca`, `restricao`, `sobrescrever` |
| `licencas_listar` | Leitura | Procedência de cada asset e os avisos que a exportação vai dar | — |

**Gerar assets** (grupo IA e projeto). Usam o modelo que o usuário escolheu no motor-llm, reservam o custo
no teto do projeto ([IA.md §10](IA.md)) e devolvem uma **tarefa**; o arquivo entra no desfazer e na
procedência.

| Ferramenta | O que faz | Parâmetros |
| --- | --- | --- |
| `asset_imagem` | Imagem em `assets/` | **`descricao`**, `evitar`, `largura` e `altura` (64..4096, padrão 1024), `transparente`, `referencias`, `semente`, `nome` |
| `asset_3d` | GLB em `assets/`. O gerador local parte de imagem: objeto inteiro, fundo liso | **`descricao`**, `imagens`, `lados` (`livre`, `frente`, `costas`, `esquerda`, `direita`), `qualidade` (`rascunho`, `final`), `triangulos_max`, `semente`, `nome` |
| `asset_aperfeicoar` | Melhora um GLB; sem `nome`, troca o original | **`arquivo`**, **`instrucao`**, `tarefa`, `imagens`, `qualidade`, `nome` |
| `asset_voz` | Fala em `audio/` | **`texto`**, `voz`, `idioma`, `instrucao` (emoção), `nome` |
| `asset_musica` | Música em `audio/`; em laço, ponha o andamento na descrição (`120 bpm`) | **`descricao`**, `duracao_s` (padrão 60, até 600), `laco` (true), `letra`, `semente`, `nome` |
| `asset_som` | Efeito sonoro em `audio/`; descrição **em inglês** (limite do modelo local) | **`descricao`**, `duracao_s` (padrão 2, até 60), `semente`, `nome` |

**Tarefas** (Leitura)

| Ferramenta | O que faz | Parâmetros |
| --- | --- | --- |
| `tarefa_estado` | Situação e, no fim, o resultado; sem `tarefa`, lista todas | `tarefa`, `esperar_s` (0..300) |
| `tarefa_cancelar` | Pede o cancelamento, também no serviço que executa | **`tarefa`** |

**Blender**

| Ferramenta | Grupo | O que faz | Parâmetros |
| --- | --- | --- | --- |
| `blender_estado` | Leitura | Instalação, ligação e tarefas; lista as operações sem abrir o programa | `operacoes`, `filtro` |
| `blender_executar` | Modelagem | Uma operação do add-on num Blender oculto, como tarefa. `python.executar` é código livre: **confirma**, salvo no modo autônomo | **`operacao`**, `argumentos`, `limite_s` (padrão 300) |
| `blender_abrir` | Modelagem | Abre o Blender com janela para o usuário; salvar lá devolve o arquivo ao projeto | `caminho` |

**O jogo de verdade**: o `evengia-runtime` em janela, com C#, HUD, menus e som. Há um por projeto, o
mesmo do "Jogar em janela" do editor.

| Ferramenta | Grupo | O que faz | Parâmetros |
| --- | --- | --- | --- |
| `jogo_abrir` | Execução | Abre o jogo, fechando o anterior | `cena`, `janela` (padrão 1280x720), `qualidade`, `passo_fixo`, `sem_vsync`, `salvar_cena` (true) |
| `jogo_fechar` | Execução | Fecha | — |
| `jogo_entrada` | Execução | Teclado, mouse, controle, menu ou ação nomeada; um tipo por chamada | `passos`, `menu`, `acionar`, `acao` com `valor` e `segundos` |
| `jogo_print` | Visão | O quadro final da janela, com HUD e menus | — |
| `jogo_erros` | Leitura | Erros de C#, da engine e do runtime; opcionalmente o log | `log`, `desde`, `limite` |
| `jogo_desempenho` | Leitura | Quadros por segundo, p99, custo do passo e tempo por etapa, depois da carga. Para medir, abra com `sem_vsync` | `segundos` (0,5..60, padrão 3), `fora_da_tela` (mede também sem apresentar: vale quando o monitor ou a área de trabalho remota prende a taxa) |
| `jogo_roteiro` | Execução | Joga um roteiro (`entrada`, `menu`, `esperar`, `conferir`, `print`) e diz se passou | `arquivo` ou `passos`, `vitoria`, `derrota`, `limite_s` (padrão 120), `falhar_com_erros`, `esperar` |
| `jogo_exportar` | IA e projeto | Exporta para Windows, como tarefa ([GUIA §27](GUIA.md#27-exportar-o-jogo)) | `nome`, `versao`, `empresa`, `icone`, `destino`, `zip` |

---

## 7. Permissões

### 7.1 Onde ficam

`<projeto>/.evengia/mcp-permissoes.ron` (`PermissionStore`, `crates/mcp/src/permissions.rs`). Se
o arquivo não existir, o servidor o cria com o padrão e um cabeçalho explicativo. O editor muda
as permissões em tempo real (`McpServer::permissoes().definir_grupo(...)`, usado pelo "Lembrar:
permitir sempre o grupo"); mudanças feitas à mão no arquivo também valem na hora (o servidor relê
quando a data de modificação muda). Cada mudança gera um `notifications/message` para os
clientes.

O MCP nunca altera esse arquivo por ferramenta: `.evengia/` é área protegida (§9). O Claude não
consegue mudar as próprias permissões.

### 7.2 Formato

```ron
(
    versao: 1,
    somente_leitura: false,
    sem_editor: recusar,
    grupos: (
        leitura: permitir,
        visao: permitir,
        modelagem: permitir,
        cena: permitir,
        jogo: permitir,
        codigo: permitir,
        execucao: confirmar,
        validacao: permitir,
        ia_projeto: confirmar,
    ),
    ferramentas: {},
)
```

| Campo | Valores | Significado |
| --- | --- | --- |
| `versao` | `1` | Versão do formato (`0` é migrado; versão maior que a suportada torna o arquivo inválido) |
| `somente_leitura` | `true`/`false` | Só passam Leitura, Visão, Validação e ferramentas com `readOnlyHint` |
| `sem_editor` | `recusar` (padrão) / `permitir` | O que fazer com "confirmar" quando não há editor para mostrar o diálogo |
| `grupos` | `permitir` / `confirmar` / `bloquear` por chave | Permissão de cada grupo (campos omitidos ficam com o padrão) |
| `ferramentas` | mapa `"nome": permissão` | Exceções por ferramenta, ex.: `{"arquivo_remover": permitir, "sim_passo": permitir}` |

Campos desconhecidos tornam o arquivo inválido.

### 7.3 Como a decisão é tomada (`permissions::avaliar`)

1. Com `somente_leitura: true`, ferramenta fora de Leitura/Visão/Validação e sem `readOnlyHint`
   é bloqueada (`fase_rodar_headless`, por exemplo, é de Execução mas se declara somente leitura).
2. Permissão do grupo e permissão da ferramenta (exceção no arquivo; senão a própria da
   ferramenta, como o `confirmar` do `arquivo_remover`; senão `permitir`).
3. Vale a **mais restritiva** (`permitir` < `confirmar` < `bloquear`).

| Decisão | O que acontece |
| --- | --- |
| `permitir` | Executa. |
| `confirmar` | Com editor: diálogo do editor. Sem editor (`HeadlessConfirm`): `sem_editor: permitir` aprova; `recusar` devolve uma recusa explicando como liberar. |
| `bloquear` | Recusa com `isError: true` e instruções; as ferramentas dos outros grupos continuam funcionando. |

Dois cuidados dependem dos argumentos da chamada: **código livre** (`python.executar` no Blender) pede
confirmação fora do modo autônomo; **fora do projeto** (`projeto_abrir`, `projeto_criar` com `pasta` quando já há projeto,
`asset_importar` de fora) pede sempre, e sem editor é recusado mesmo com `sem_editor: permitir`.

**Trocar o que já existe** (`projeto_criar` com `sobrescrever: true`, ou só o `projeto.evengia.ron` sem ele) segue a mesma regra de perguntar sempre. A pergunta lista os
arquivos que sairiam; os de conteúdo igual não contam, e só o que estava na lista pode ser trocado. Antes, o que havia vai
para `.evengia/desfazer/copias/<data>-<id>/`, com `indice.txt`, e continua lá depois de fechar o Studio: as 20 cópias mais
novas ficam sempre, as outras por 90 dias. Se a cópia falhar, nada é trocado.
As outras ferramentas que trocam ou apagam um arquivo do projeto não fazem esta pergunta, mas guardam do mesmo jeito o que
está no disco, sempre que não for o que uma ferramenta da sessão deixou ali: o que a pessoa muda no meio da sessão também fica.
Remover uma pasta grande ocupa o dobro do espaço dela (desfazer e cópias), que só volta quando as cópias vencem. Passam todas por `Desfazer::antes_de_gravar`, e um teste
percorre o catálogo. Fica de fora o que o Python livre do Blender grava por conta própria.
Se todos os arquivos que sairiam são iguais aos de um projeto recém-criado, esta pergunta não aparece, e a cópia é feita do
mesmo jeito; basta um diferente para ela aparecer, com todos. A confirmação que as permissões já pedem continua valendo. O nome
do projeto não conta como mudança. Cena aberta com mudanças por
salvar entre os arquivos: recusa até salvar. Uma versão anterior da Evengia aberta no mesmo projeto pode apagar a pasta
`copias` quando ela está há mais de 7 dias sem mudança.

#### 7.3.1 O primeiro projeto

`projeto_criar` dispensa a pergunta do grupo quando a pasta de trabalho não tem projeto, nem nela nem numa subpasta direta
(`mcp::criacao_livre`): vale para o primeiro, e o seguinte pergunta. Só essa chamada, e só para criar: o arquivo de permissões não muda, e abrir o jogo, apagar, exportar, `projeto_abrir` e o resto do
grupo continuam como estão. Um grupo ou ferramenta em `bloquear`, a regra própria `"projeto_criar": confirmar`, o modo
somente leitura e um arquivo de permissões inválido valem mais.

| Limite | O que acontece |
| --- | --- |
| O destino é a pasta de trabalho ou uma subpasta direta que ainda não existe | caminho canônico, com links, junções, maiúsculas e nomes curtos resolvidos; `..`, rede e o que sai da pasta são recusados |
| Nada é trocado | todos os destinos são conferidos antes; um que exista recusa tudo e é citado. Cada arquivo nasce com `create_new`, e uma falha no meio retira só o que a chamada criou |
| Fora de lugares do sistema | raiz de disco, pasta do usuário, Área de Trabalho, Documentos e Downloads pedem uma subpasta; Windows, Arquivos de Programas, `ProgramData` e `AppData`, nem isso. As pastas são perguntadas ao sistema |
| Fora de outro projeto | recusa se a pasta estiver dentro de um projeto da Evengia |

Fora desses limites, a chamada não é proibida: volta a pergunta de sempre, e a recusa traz o motivo. O arquivo não distingue
um `ia_projeto: confirmar` escrito à mão do padrão; para ser perguntado sempre, escreva `"projeto_criar": confirmar` em
`ferramentas`. Com `sobrescrever: true`, a confirmação é a de sempre. Na própria pasta de trabalho, `.mcp.json` e `.claude/` ficam como
estão. O projeto numa subpasta nasce com o `mcp-permissoes.ron` padrão.

### 7.4 Modo autônomo e teto de gasto

O usuário liga o modo autônomo por projeto, no editor. Ele libera todos os grupos sem confirmação, com
ou sem editor aberto, mas não derruba `somente_leitura`, o bloqueio de uma ferramenta pelo nome nem os
cuidados de "fora do projeto". O teto de gasto vale para qualquer cliente. Os dois ficam em
`%APPDATA%/Evengia/ia/` e nenhuma ferramenta os muda; o que cada um significa está no
[GUIA.md §25](GUIA.md#25-gasto-modo-autônomo-e-licenças).

### 7.5 Arquivo inválido

Arquivo inválido (sintaxe, campo desconhecido, versão nova) ou ilegível: o servidor entra em
**somente leitura** até ele ser corrigido (ou apagado, para voltar ao padrão), e as recusas
explicam o erro. `mcp_permissoes` mostra o estado efetivo.

---

## 8. Histórico e desfazer

### 8.1 Histórico do MCP (toda chamada)

Toda chamada vira uma `HistoryEntry` (`crates/mcp/src/history.rs`):

| Campo | Conteúdo |
| --- | --- |
| `autor` | `"Claude"` (`AUTOR_CLAUDE`), ou `"Estúdio"` para o agente do chat |
| `ferramenta`, `grupo` | Nome e chave do grupo |
| `resumo_argumentos` | Argumentos com textos longos abreviados |
| `resultado` | `{"estado": "sucesso"}`, `{"estado": "erro", "mensagem": ...}` ou `{"estado": "recusado", "motivo": ...}` |
| `horario`, `horario_unix_ms` | Início da chamada (ISO 8601 UTC e ms) |
| `duracao_ms` | Duração, incluindo a espera por confirmação |
| `sessao`, `cliente` | Sessão MCP e cliente informado no `initialize` |

Destinos: memória (últimas 200, lidas por `mcp_historico`), arquivo
`<projeto>/.evengia/mcp-historico.log` (uma linha JSON por ação, rodado em 10 MiB para
`mcp-historico.1.log`) e o painel do editor. Chamadas canceladas também entram.

### 8.2 Desfazer da cena (autor `claude`)

- As ferramentas que alteram a cena aplicam `SceneOp` com `Author::Claude`
  (`Ctx::aplicar` em `crates/mcp/src/engine/mod.rs`), um passo de desfazer por chamada
  (`cena_aplicar_ops` com `passo_unico` junta várias operações num passo só).
- O histórico de edição (`world::edit`) registra o autor de cada passo: `user`, `claude`,
  `script` ou `ai-builder` (`mcp::history::AUTOR_CLAUDE_ID` = `claude`). Veja com
  `historico_edicao`.
- `desfazer` só desfaz passos do Claude por padrão (`apenas_claude: true`), para não apagar uma
  edição do usuário; `refazer` refaz.
- Com o editor aberto, o desfazer é o mesmo do editor (Ctrl+Z do usuário também desfaz o que o
  Claude fez).
- Mudanças só no mundo vivo (tocar, passos, ações de personagem, eventos, despawn, carregar
  snapshot) não são passos de edição da cena autoral.
- Edições de **arquivo** (ferramentas de arquivo, geração, importação, Blender) entram no mesmo desfazer,
  na ordem em que aconteceram. Se o arquivo mudou depois, `desfazer` recusa e pede `forcar`. O que o
  Python livre do Blender grava fora do argumento de saída não entra.

---

## 9. Segurança

### 9.1 Só loopback

- O HTTP só escuta em `127.0.0.1` (`validar_endereco`); qualquer outro endereço é recusado com
  "endereço … recusado: o servidor MCP só escuta em 127.0.0.1".
- `editor.json` apontando para fora de `127.0.0.1` é ignorado.
- `Origin` e `Host` não locais, e pedido que o navegador marca como de outro site (`Sec-Fetch-Site`),
  recebem `403`. O canal de controle do jogo não fala HTTP e exige a chave da sessão na primeira linha.
- As ferramentas de arquivo não leem `.evengia/api*.json` nem `.evengia/controle/`: são as chaves da API
  gRPC e do jogo aberto.

### 9.2 Sandbox de caminhos (`ProjectSandbox`)

- Caminhos relativos partem da raiz do projeto.
- Caminhos absolutos só são aceitos se caírem **dentro** da pasta do projeto; fora dela, recusa
  "acesso recusado: `…` fica fora da pasta do projeto".
- `..` que sairia da raiz é recusado.
- Caminho relativo a uma unidade (`C:pasta`) e prefixo de unidade no meio do caminho são
  recusados.
- Links simbólicos e junções são resolvidos (canonicalizando o ancestral existente mais
  profundo); se o destino real sair do projeto, o caminho é recusado. `arquivo_remover` remove o
  próprio link, não o destino.
- No Windows: recusa `<>:"|?*` (o `:` abriria um fluxo alternativo), caracteres de controle,
  nomes terminados em ponto ou espaço e nomes de dispositivo (`CON`, `PRN`, `AUX`, `NUL`,
  `CONIN$`, `CONOUT$`, e `COM`/`LPT` seguidos de um dígito), com ou sem extensão.
- Áreas protegidas (`CAMINHOS_PROTEGIDOS_PADRAO`): `.evengia/`, `.claude/`, `.git/` e
  `.mcp.json` podem ser lidas, mas nunca alteradas — o Claude não muda as próprias
  permissões, ganchos nem registros de servidor.
- **Código livre não é contido pela sandbox**: scripts C# e Python no Blender rodam como o usuário. O C#
  só sobe em execução autorizada; o Python pede confirmação ou o modo autônomo.
- As ferramentas da engine passam os caminhos pela sandbox e pela checagem da própria engine
  (erro de permissão da `api` vira recusa).

Recusas aparecem no histórico como "recusado" (e não como "erro").

---

## 10. Usando com o Claude Code

### 10.1 Abrir o projeto

```powershell
cd D:\meus_jogos\vale_da_lama      # pasta com projeto.evengia.ron e .mcp.json
claude
```

Na primeira vez, aprove o servidor `evengia` do `.mcp.json`. Com `/mcp` dentro do Claude Code dá
para ver o estado do servidor e as ferramentas. Se o editor estiver aberto no mesmo projeto, o
Claude mexe na mesma cena que você vê; senão, numa engine headless.

O `CLAUDE.md` do modelo de projeto (`templates/projeto/CLAUDE.md`) explica ao Claude o servidor
MCP, as pastas, os formatos e as regras de segurança.

### 10.2 Exemplos de pedidos

| Pedido | Ferramentas prováveis |
| --- | --- |
| "O que tem nesta cena?" | `cena_ler`, `entidades_listar` |
| "Tire um print da câmera ativa e outro mostrando a temperatura." | `print` (`visualizacao: "temperatura"`) |
| "Ponha uma rocha ao lado da árvore, assentada no chão." | `entidades_listar`, `rocha_gerar` (`posicao`, `no_chao`) |
| "Crie uma chuva forte sobre o vale e mostre a lama se formando." | `fonte_criar` (`tipo: "chuva"`), `print_sequencia` |
| "Coloque uma casa de pedra com chaminé." | `prefab_colocar` (`params: {"material": "pedra", "com_chamine": true}`) |
| "Quando o jogador tiver 3 chaves, abra a porta." | `jogo_regra` (`quando: "var(\"chaves\") >= 3"`) |
| "Rode a fase por 30 segundos e diga se dá para vencer." | `cena_salvar`, `fase_rodar_headless` (pede confirmação) |
| "Faça um jogo de corrida a partir do modelo." | `modelos_de_jogo`, `projeto_criar`, `jogo_abrir`, `jogo_print` |
| "Gere uma caixa de madeira 3D e ponha na cena." | `asset_imagem`, `asset_3d`, `tarefa_estado`, `cena_aplicar_ops` |
| "Jogue a fase 1, veja se dá erro e meça o desempenho." | `jogo_abrir` (`sem_vsync`), `jogo_roteiro`, `jogo_erros`, `jogo_desempenho` |
| "Valide o projeto antes de terminar." | `projeto_validar` (`scripts: true`) |
| "Desfaça o que você fez por último." | `historico_edicao`, `desfazer` |
| "Salve a cena." | `cena_salvar` |

### 10.3 Sem interação (`claude -p`)

```powershell
claude -p "Liste os prefabs do projeto e resuma os parâmetros de cada um" `
  --mcp-config .mcp.json --strict-mcp-config --allowedTools "mcp__evengia__*"
```

Sem editor, ferramentas que pedem confirmação (Execução, IA e projeto, `arquivo_remover`) são
recusadas, a menos que o arquivo de permissões libere o grupo/ferramenta ou tenha
`sem_editor: permitir`.

---

## 11. Estendendo: provedores de ferramentas

A engine registra ferramentas implementando `ToolProvider` (como o `EngineToolsProvider`):

```rust
use mcp::{McpConfig, McpServer, ToolDef, ToolGroup, ToolOutput, ToolProvider};
use serde_json::{Value, json};

struct MinhasFerramentas;

impl ToolProvider for MinhasFerramentas {
    fn nome(&self) -> &str { "minhas" }
    fn ferramentas(&self) -> Vec<ToolDef> {
        vec![ToolDef::new(
            "minha_consulta",
            ToolGroup::Leitura,
            "Minha consulta",
            "Mostra algo do projeto.",
            json!({ "type": "object", "properties": {}, "additionalProperties": false }),
            |_args: Value, _ctx| async move { Ok(ToolOutput::texto("...")) },
        )
        .somente_leitura()]
    }
}

let servidor = McpServer::new(McpConfig::new("D:/meu_projeto").modo("editor"))?
    .with_provider(MinhasFerramentas);
```

- Marcadores: `.somente_leitura()`, `.destrutiva()`, `.aditiva()`, `.idempotente()`,
  `.mundo_aberto()`, `.com_saida(schema)`, `.com_permissao_padrao(p)`.
- Resultado: `ToolOutput::texto`, `texto_e_json`, `json`, `png`; erro: `ToolError::new` ou
  `ToolError::recusa` (recusa de segurança).
- Contexto: `ctx.log(...)`, `ctx.progresso(...)`, `ctx.sandbox()`, `ctx.projeto()`.
- Nomes: 1 a 128 caracteres entre letras ASCII, dígitos, `_`, `-` e `.`; nome repetido entre
  provedores é erro.
- Provedores entram e saem em tempo real (`adicionar_provedor`, `remover_provedor`), avisando os
  clientes com `tools/list_changed`.
- Engine já aberta: `EngineToolsProvider::new(handle, sandbox)`; aberta sob demanda:
  `EngineToolsProvider::com_fonte(FonteEngine::sob_demanda(...), sandbox)`.

Exemplo com um provedor próprio (`demo_print` no grupo Visão, `demo_simular` em Execução com
progresso) e um `HistorySink` que imprime no stderr:

```powershell
cargo run -p mcp --example servidor_exemplo -- D:\meu_projeto
cargo run -p mcp --example servidor_exemplo -- D:\meu_projeto --http 127.0.0.1:0
```

---

## 12. Solução de problemas

| Sintoma | Causa provável | O que fazer |
| --- | --- | --- |
| Claude Code não acha `evengia-mcp` | Executável fora do `PATH` | Ponha `target\release` no `PATH` ou use o caminho completo em `command` |
| Servidor `evengia` pendente | Servidores do `.mcp.json` precisam de aprovação | Aprove no Claude Code (`claude mcp list` mostra o estado) |
| "a pasta do projeto `…` não existe" | `--projeto` aponta para pasta inexistente | Corrija `args` no `.mcp.json` |
| Só aparecem ferramentas de arquivo e `engine_info` | Pasta sem `projeto.evengia.ron` | Rode na pasta do projeto ou passe `--projeto` |
| "a engine não abriu neste projeto: …" | Erro ao abrir o projeto/cena no modo headless | Corrija o projeto (`projeto_validar`) e reinicie o servidor MCP |
| "Recusado: … pertence ao grupo …, que está bloqueado" | Grupo em `bloquear` | Troque a chave do grupo para `permitir` ou `confirmar` em `.evengia/mcp-permissoes.ron` (ou no editor) |
| "Recusado: … exige confirmação do usuário, e não há editor …" | `confirmar` sem editor e `sem_editor: recusar` (padrão de Execução e IA e projeto) | Abra o editor; ou mude o grupo/ferramenta para `permitir`; ou use `sem_editor: permitir` |
| "Recusado: o MCP deste projeto está em modo somente leitura" | `somente_leitura: true` | Troque para `false` |
| "o arquivo de permissões do MCP é inválido" | Sintaxe RON, campo desconhecido ou versão nova | Corrija o arquivo ou apague-o para voltar ao padrão |
| "acesso recusado: `…` fica fora da pasta do projeto" | Caminho absoluto fora do projeto, `..` ou link para fora | Use caminhos relativos ao projeto |
| "acesso recusado: `…` é protegido" | Escrita em `.evengia/`, `.claude/`, `.git/` ou `.mcp.json` | Essas áreas só o usuário altera |
| "esta sessão não tem capturador de tela (sem render)" | `--sem-render` ou sessão sem render | Rode sem `--sem-render` ou abra pelo editor |
| Primeiro `print` demora | O modo headless inicializa a GPU no primeiro print | Normal: só o primeiro |
| `scripts_estado` sem host | No modo headless o host sobe na primeira ferramenta de Execução autorizada | Use `scripts_validar`, ou autorize uma execução |
| "Recusado: … é pago, e este projeto não tem um teto que o limite" | Geração ou conversa paga sem teto | O usuário define o teto no chat do editor ou com `evengia teto` |
| "… age fora da pasta do projeto, sempre exige confirmação …" | `projeto_abrir`, `projeto_criar` com `pasta` havendo projeto, ou importação de fora, sem editor | Abra o projeto no editor para confirmar |
| `jogo_abrir` não acha o runtime | `evengia-runtime` não está ao lado do servidor | Compile o `runtime` ou defina `EVENGIA_RUNTIME` |
| `desfazer` recusou | O último passo não é do Claude | Confira `historico_edicao`; use `apenas_claude: false` só se o usuário pedir |
| Ponte não conecta ao editor | `editor.json` com PID morto, porta fechada ou endereço não local | O `evengia-mcp` cai para o modo headless sozinho; `--headless` força |
| "não foi possível escutar em 127.0.0.1:47961" | Porta ocupada | Feche o outro processo ou use `--http 127.0.0.1:<outra porta>` (o editor escolhe outra sozinho) |
| "endereço … recusado: o servidor MCP só escuta em 127.0.0.1" | `--http` com `0.0.0.0`, IPv6 ou IP da rede | Use `127.0.0.1` |
| HTTP `403` | `Origin` ou `Host` não locais | Acesse por `127.0.0.1`/`localhost` |
| HTTP `400`/`404` | Falta `Mcp-Session-Id` ou sessão encerrada | Envie `initialize` de novo |
| Saída estranha no protocolo | Algo escrevendo no stdout | Logs vão no stderr; ajuste com `EVENGIA_LOG` |

---

## 13. Referências no código

| Tema | Arquivo |
| --- | --- |
| Executável e flags | `crates/cli/src/bin/evengia-mcp.rs`, `crates/cli/src/servidor_mcp.rs` |
| Escolha de modo, `EngineHeadless`, descoberta do projeto | `crates/mcp/src/launcher.rs` |
| `editor.json`, PID, detecção | `crates/mcp/src/editor.rs` |
| Ponte stdio ↔ HTTP | `crates/mcp/src/bridge.rs` |
| HTTP (rotas, cabeçalhos, códigos) | `crates/mcp/src/http.rs` |
| Servidor, instruções ao Claude, fluxo de `tools/call` | `crates/mcp/src/server.rs` |
| Grupos, `ToolDef`, `ToolProvider` | `crates/mcp/src/tool.rs` |
| Ferramentas da engine | `crates/mcp/src/engine/{leitura,visao,modelagem,cena,jogo,execucao,validacao,projeto,ia,criacao,assets,blender,jogo_real,tarefas}.rs` |
| Ferramentas de arquivo e internas | `crates/mcp/src/tools/arquivos.rs`, `crates/mcp/src/tools/interno.rs` |
| Validação de argumentos | `crates/mcp/src/schema.rs` |
| Revisões do protocolo | `crates/mcp/src/protocol.rs` |
| Permissões | `crates/mcp/src/permissions.rs` |
| Histórico | `crates/mcp/src/history.rs` |
| Sandbox e glob | `crates/mcp/src/sandbox.rs`, `crates/mcp/src/glob.rs` |
| MCP no editor | `crates/editor/src/claude.rs` |
| Exemplo de provedor | `crates/mcp/examples/servidor_exemplo.rs` |
| Autores do desfazer | `crates/world/src/edit/mod.rs` |
