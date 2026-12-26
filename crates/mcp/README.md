# `mcp`: servidor MCP da Evengia

Servidor [Model Context Protocol](https://modelcontextprotocol.io) para o Claude Code trabalhar
dentro do projeto (no terminal, no `claude` CLI ou em `claude -p`): modelar, montar cenas, tirar
prints, escrever código e arquivos, rodar a simulação e validar. O MCP é mais um cliente da
`api`, igual ao editor e aos scripts: cada alteração entra no desfazer e no histórico do `world`
com o autor **claude**, cada chamada passa por permissões por grupo e fica no histórico do MCP
marcada como **Claude**.

O executável `evengia-mcp` fica no crate `cli` (que tem o render para os prints); a lógica está
aqui (`mcp::launcher`). O editor embute o servidor HTTP (`http::HttpServer`) com
`EngineToolsProvider::new(handle, sandbox)` e o anuncia em `.evengia/editor.json`.

## Como rodar

```text
evengia-mcp [--projeto <pasta>] [--headless] [--cena C] [--sem-render]   # stdio (o que o Claude Code usa)
evengia-mcp [--projeto <pasta>] --http [127.0.0.1:47961] [--anunciar]
evengia mcp ...                                                          # o mesmo, pelo evengia
evengia servidor --mcp                                                   # engine + gRPC + MCP HTTP anunciado
```

- **stdio** (padrão): se `<projeto>/.evengia/editor.json` anuncia um editor vivo
  (`{"mcp_http":"127.0.0.1:47961","pid":1234}`, PID conferido no kernel e porta respondendo), o
  processo faz a **ponte stdio ↔ HTTP** com ele; senão abre a **engine headless** no próprio
  processo (`api::EngineHandle`, com voltar no tempo; os scripts C# sobem na
  primeira ferramenta de Execução autorizada) e um **render headless** para
  os prints (GPU inicializada em segundo plano logo na abertura). `--headless` ignora o editor.
  A ponte refaz a sessão se o editor reiniciar e assume em modo headless se ele fechar.
- **`--http`**: servidor Streamable HTTP próprio (só 127.0.0.1). `--anunciar` escreve
  `editor.json` com o PID deste processo (apagado ao sair com Ctrl+C).
- `--projeto` ausente: procura `projeto.evengia.ron` subindo a partir da pasta atual.
- Pasta sem `projeto.evengia.ron`: só as ferramentas de arquivo e `engine_info`.
- O protocolo vai só no stdout; os logs vão no stderr (nível em `EVENGIA_LOG`) e no `LogBuffer`
  da engine (ferramenta `logs_ler`).

Registro no projeto (o `evengia novo` já cria; uma única aprovação no Claude Code):

```json
{
  "mcpServers": {
    "evengia": { "type": "stdio", "command": "evengia-mcp", "args": ["--projeto", "."] }
  }
}
```

`evengia novo <pasta> --mcp-absoluto` grava o caminho absoluto do `evengia-mcp` em vez de depender
do PATH.

## Protocolo

- JSON-RPC 2.0; revisões **2025-06-18** (referência), **2025-03-26**, **2025-11-25** e
  **2024-11-05**. Revisão pedida e suportada é devolvida igual; desconhecida recebe a mais nova
  suportada (2025-11-25).
- `initialize` (serverInfo `evengia`, capacidades `tools.listChanged` e `logging`, instruções
  para o Claude), `notifications/initialized`, `ping` (aceito antes do `initialize`),
  `tools/list` (paginação por `cursor`/`nextCursor`), `tools/call`, `logging/setLevel`,
  `notifications/cancelled` (aborta a chamada; não há resposta).
- Saídas do servidor: `notifications/tools/list_changed`, `notifications/message`,
  `notifications/progress` (quando o cliente manda `_meta.progressToken`).
- Resultado de ferramenta: `content` com `{type:"text"}` e
  `{type:"image", data:<base64>, mimeType:"image/png"}`, `isError` para erros da ferramenta e
  `structuredContent` (a partir de 2025-06-18). Em 2025-03-26 saem `title`, `_meta`,
  `outputSchema` e `structuredContent`.
- Erros: `-32700` JSON inválido, `-32600` requisição inválida (inclusive antes do `initialize`),
  `-32601` método inexistente, `-32602` parâmetros inválidos (ferramenta desconhecida, cursor,
  nível de log), `-32603` erro interno. Argumentos que não batem com o `inputSchema` viram
  `isError` com a lista de problemas (o Claude corrige sozinho).
- Lotes JSON-RPC só na revisão 2025-03-26 (e 2024-11-05); `initialize` nunca em lote.
- Streamable HTTP: `POST /mcp` (JSON, ou SSE quando o cliente só aceita SSE ou pede progresso),
  `GET /mcp` (SSE de notificações, um por sessão; outro recebe 409), `DELETE /mcp` (204).
  Sessão criada no `initialize` (`Mcp-Session-Id`); sem ela 400, desconhecida 404.
  `MCP-Protocol-Version` não suportado ou diferente do negociado: 400. `Origin` só ausente ou
  localhost e `Host` só local (403 nos demais, contra DNS rebinding). Corpo só
  `application/json` (415). Sessões ociosas por 30 min sem fluxo aberto são encerradas.

## Ferramentas

Nos 9 grupos de permissão:

| Grupo | Ferramentas |
| --- | --- |
| Leitura | `mcp_permissoes`, `mcp_historico`, `engine_info`, `projeto_info`, `cena_ler`, `entidades_listar`, `entidade_inspecionar`, `superficie_em`, `corpo_inspecionar`, `particulas_ler`, `material_inspecionar`, `simulacao_estado`, `logs_ler`, `historico_edicao`, `cameras_listar`, `jogo_estado`, `jogo_avaliar`, `snapshots_listar`, `scripts_estado`, `eras_linha_do_tempo`, `jogo_erros`, `jogo_desempenho`, `tarefa_estado`, `tarefa_cancelar`, `modelos_de_jogo`, `licencas_listar`, `blender_estado` |
| Visão | `print`, `print_sequencia`, `jogo_print` |
| Modelagem | `sdf_criar`, `sdf_editar`, `terreno_gerar`, `arvore_gerar`, `rocha_gerar`, `corpo_gerar`, `gerador_criar`, `modelo_importar`, `mundo_gerar`, `material_criar`, `visual_criar`, `asset_importar`, `blender_executar`, `blender_abrir` |
| Cena | `cena_aplicar_ops`, `prefab_colocar`, `entidade_mover`, `entidade_remover`, `entidade_propriedade`, `entidade_renomear`, `material_pintar`, `ambiente_definir`, `fonte_criar`, `luz_criar`, `camera_definir`, `camera_ativar`, `marcador_criar`, `cena_nova`, `cena_salvar`, `cena_carregar`, `desfazer`, `refazer`, `snapshot_salvar`, `snapshot_carregar`, `prefab_criar` |
| Jogo | `jogo_op`, `jogo_gatilho`, `jogo_regra`, `jogo_elemento`, `jogo_elemento_remover`, `jogo_variavel`, `jogo_evento`, `ui_escrever` |
| Código e arquivos | `arquivo_listar`, `arquivo_ler`, `arquivo_escrever`, `arquivo_editar`, `arquivo_remover` |
| Execução | `sim_tocar`, `sim_pausar`, `sim_passo`, `sim_voltar`, `sim_velocidade`, `fase_rodar_headless`, `personagem_acao`, `jogo_interagir`, `dialogo_responder`, `jogo_respawn`, `entidade_despawn`, `musculos_definir`, `replay_gravar`, `replay_reproduzir`, `jogo_abrir`, `jogo_fechar`, `jogo_entrada`, `jogo_roteiro` |
| Validação | `scripts_validar`, `scripts_formatar`, `projeto_validar`, `jogo_analisar` |
| IA e projeto | `projeto_empacotar`, `eras_avancar`, `eras_abrir`, `projeto_criar`, `projeto_abrir`, `jogo_exportar`, `asset_imagem`, `asset_3d`, `asset_aperfeicoar`, `asset_voz`, `asset_musica`, `asset_som` |

Com a feature `ia` (ligada no build padrão), o grupo IA e projeto
ganha `ia_rascunho_fase`, `ia_rascunho_aplicar` (aplica com autor `claude`), `ia_playtest`,
`experimento_iniciar`, `experimento_estado` e `experimento_parar`.

Detalhes que valem para todas:

- Alterações de cena viram `world::SceneOp` aplicadas com `Author::Claude` num passo de desfazer
  (`historico_edicao` mostra; `desfazer` só desfaz passos do Claude, a menos que se peça o
  contrário).
- Vetores são `[x, y, z]`. As transformações aceitam `posicao`, `rotacao_graus` (Euler XYZ) e
  `escala`.
- `print`: câmera ativa, id de câmera, `head:<entidade>` (olhos de um corpo) ou `editor` (no
  headless, vista geral), com visualização de depuração opcional (temperatura, umidade, tensão,
  vento, lod). A resposta é PNG em `{type: "image"}`.
- Validação: `projeto_validar` confere o esquema de cenas, prefabs, materiais, compostos, regras,
  UI, corpos, geradores, SDF, assets e regras de música (`arquivo:linha:coluna: erro[código]`).
  `scripts_validar` usa `evengia-scripthost --check`.
- Caminhos passam pela `ProjectSandbox` (fora do projeto ou em área protegida é recusado), além
  da checagem da própria engine.

- **O jogo de verdade:** `jogo_abrir` abre o `evengia-runtime` e as demais `jogo_*` o comandam por um
  canal local com chave por sessão (`runtime::controle`): C#, HUD, menus, som e o quadro final.
- **Tarefas longas** (`asset_*`, `blender_executar`, `jogo_exportar`) devolvem um id na hora;
  `tarefa_estado` traz o andamento e o resultado, e `tarefa_cancelar` para também no serviço.
- **Geração** passa pelo `motor::Motor`. O custo é reservado antes no livro do projeto
  (`mcp::Consentimento`), o mesmo da conversa: sem teto definido pelo usuário, nada pago passa. Licença e
  memória são do `motor::Fiscal`. Cada
  arquivo entra em `assets/procedencia.ron`.
- **Desfazer:** edições de arquivo e de cena entram na mesma ordem. Se o arquivo mudou depois, o
  desfazer recusa e pede `forcar`.

## Segurança

- **Modo autônomo:** o usuário liga por projeto, no editor. Libera todos os grupos sem confirmação, com
  ou sem editor aberto. Continuam valendo o modo somente leitura e o bloqueio de uma ferramenta pelo
  nome, e o que age fora da pasta (`projeto_abrir`, `projeto_criar` com `pasta`, `asset_importar` de
  fora, `jogo_exportar` com `destino`) sempre pede confirmação. A exceção é o destino
  padrão de `jogo_exportar`, `<projeto>-exportado`, que a chamada não escolhe. A decisão fica em `%APPDATA%/Evengia/ia/`, fora do alcance das
  ferramentas de arquivo e de projetos baixados.
- **Código livre:** scripts C# e Python no Blender rodam como o usuário e não são contidos pela sandbox de
  arquivos. O C# só sobe em execução autorizada; o Python pede confirmação ou o modo autônomo.

- Só 127.0.0.1. `editor.json` apontando para outro endereço é ignorado.
- `ProjectSandbox`: caminhos relativos partem da raiz; absolutos só dentro dela; `..` que sai é
  recusado; links e junções são resolvidos (o destino real precisa estar no projeto); no Windows
  são recusados `:` (fluxos alternativos), `<>"|?*`, nomes de dispositivo (`CON`, `NUL`...) e
  nomes terminados em ponto ou espaço.
- `.evengia/`, `.claude/`, `.git/` e `.mcp.json` podem ser lidos, mas nunca alterados (o Claude
  não consegue mudar as próprias permissões nem ganchos).

## Permissões

Arquivo `<projeto>/.evengia/mcp-permissoes.ron` (criado com o padrão na primeira execução):

```ron
(
    versao: 1,
    somente_leitura: false,
    sem_editor: recusar,          // "confirmar" sem editor aberto: recusar | permitir
    grupos: (
        leitura: permitir, visao: permitir, modelagem: permitir, cena: permitir,
        jogo: permitir, codigo: permitir, execucao: confirmar, validacao: permitir,
        ia_projeto: confirmar,
    ),
    ferramentas: {},              // exceções, ex.: {"arquivo_remover": permitir}
)
```

- Valores `permitir`, `confirmar`, `bloquear`; entre grupo e ferramenta vale o mais restritivo.
- `somente_leitura: true`: só passam Leitura, Visão, Validação e ferramentas `readOnlyHint`.
- Mudanças valem na hora: pela API (`McpServer::permissoes().definir_grupo(...)`, usada pelo
  editor) ou editando o arquivo (relido quando a data muda). Cada mudança gera
  `notifications/message` para os clientes.
- Arquivo inválido (sintaxe, campo desconhecido, versão nova): o servidor entra em somente
  leitura e as recusas explicam o erro.
- Recusas voltam como `isError` com instruções de como liberar; as outras ferramentas
  continuam funcionando.

## Histórico

Cada chamada vira `HistoryEntry { autor: "Claude", ferramenta, grupo, resumo_argumentos,
resultado: sucesso | erro | recusado, horario, duracao_ms, sessao, cliente }`, enviada a todos os
`HistorySink`: memória (`McpServer::historico_recente`), arquivo
`<projeto>/.evengia/mcp-historico.log` (uma linha JSON por ação, rodado em 10 MiB) e os que o
editor registrar. Chamadas canceladas também entram.

## API para a engine e o editor

```rust
// Editor: engine já aberta, servidor HTTP embutido e anunciado ao evengia-mcp.
let servidor = McpServer::new(McpConfig::new(projeto).modo("editor"))?
    .with_confirm_handler(Arc::new(DialogoDoEditor))   // impl ConfirmHandler
    .with_history_sink(Arc::new(PainelDeHistorico));   // impl HistorySink
servidor.adicionar_provedor(Arc::new(EngineToolsProvider::new(handle.clone(), servidor.sandbox().clone())))?;
let http = mcp::http::HttpServer::iniciar(servidor.clone(), "127.0.0.1:47961".parse()?).await?;
let _anuncio = mcp::editor::AnuncioEditor::publicar(servidor.sandbox().raiz(), http.endereco())?;
servidor.permissoes().definir_grupo(ToolGroup::Execucao, Permissao::Bloquear)?;

// Headless: a engine abre sob demanda (as ferramentas aparecem na hora).
let fabrica = EngineHeadless::new().com_captura(Arc::new(|| Box::new(MeuCapturador) as Box<dyn api::FrameCapture>));
mcp::launcher::executar(LaunchOptions::default(), Arc::new(fabrica)).await?;
```

- `EngineToolsProvider::new(handle, sandbox)` / `com_fonte(FonteEngine::sob_demanda(..), sandbox)`.
- Ferramenta própria: `ToolDef::new(nome, grupo, título, descrição, input_schema, |args, ctx| async { .. })`
  com `.somente_leitura()`, `.destrutiva()`, `.aditiva()`, `.idempotente()`, `.com_saida(schema)`,
  `.com_permissao_padrao(p)`; devolve `ToolOutput` (`texto`, `texto_e_json`, `json`, `png`) ou
  `ToolError` (`new`, `recusa`); `ctx.log(..)`, `ctx.progresso(..)`, `ctx.sandbox()`.
- `mcp::validacao::{validar, validar_projeto, validar_scripts, formatar_scripts}` e
  `mcp::fase::rodar_fase` (também usados pelo `evengia validar` e `evengia rodar`).
- **Regra de crescimento**: toda operação nova da `api` ganha a sua ferramenta em
  `src/engine/<grupo>.rs`, na mesma fase em que é criada.

## Verificação

- Protocolo, transportes, permissões e sandbox: ver as chamadas e respostas da etapa anterior
  (stdio, HTTP com curl, ponte e `claude -p` com as ferramentas de arquivo).
- Ponta a ponta com o Claude Code real (cena por MCP, print < 1 s, script com erro e correção,
  escrita fora recusada, Execução bloqueada, desfazer): conferido na versão
  1: as ferramentas da versão 2 ainda não foram executadas.

## Limitações

- Sem viewport de editor no modo headless: `print` com `camera: "editor"` usa a vista geral.
- O primeiro print do modo headless espera a GPU inicializar (segundos no build debug, compilação
  de shaders); depois disso cada print leva dezenas a centenas de ms.
- `fase_rodar_headless` com scripts C# roda no máximo a 4 vezes o tempo real, porque eles respondem por
  gRPC, no tempo deles; o resultado pode variar entre execuções.
- O que o Python livre do Blender grava fora do argumento de saída não entra no desfazer.
- Sem retomada de fluxo SSE (`Last-Event-ID`); a ponte reabre o fluxo `GET` se ele cair.
- A confirmação sem editor é recusar ou aprovar por política; não usa `elicitation` do cliente.
