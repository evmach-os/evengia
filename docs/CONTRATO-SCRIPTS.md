# Contrato: scripts dentro do processo

Os scripts do jogo rodam no processo do jogo e chamam a engine direto, sem rede. O gRPC continua para
ferramentas, IAs e, como opção de depuração, para o host C# em processo separado.

## 1. Linguagem

- Uma por projeto: `csharp`, `lua` ou `typescript` (`javascript` é sinônimo: `.ts` e `.js` rodam no mesmo motor e podem
  andar juntos), em `projeto.evengia.ron`:

  ```ron
  configuracoes: { "scripts": { "linguagem": "csharp", "tempo_maximo_ms": 50, "orcamento_ms": 3.0 } }
  ```

- Sem declaração, vale o que houver em `scripts/` (`.cs`, `.lua`, `.ts` ou `.js`; `bin/`, `obj/`, pastas ocultas e
  `.d.ts` não contam). Duas linguagens juntas, ou arquivo de linguagem diferente da declarada, dão erro com
  um arquivo de cada.
- `world::linguagem_dos_scripts(&Project) -> Result<Option<Linguagem>, String>` responde para todos.

## 2. Tabela única

A tabela é `proto/evengia/v1/{engine,gameplay}.proto`. Dela saem:

| Quem | Como |
| --- | --- |
| Rust (`api::scripts::tabela`) | uma linha por função, ligada à mesma implementação que atende o gRPC |
| C# | `Evengia.Protocol`, gerado pelo `Grpc.Tools`; o `Evengia.Sdk` fica por cima, sem mudança |
| Lua e TypeScript | funções montadas do descritor; `evengia.lua` e `evengia.d.ts` gerados para o editor de texto |

- Todas as funções entram, menos `Events.Subscribe`: os eventos chegam pelo ponto fixo. Um teste compara a
  tabela com o descritor, para nenhuma função nova ficar de fora.
- Erro = código do gRPC e mensagem, os mesmos nos dois caminhos.

## 3. Execução

1. **Ponto fixo:** fim de cada passo, depois da física, das regras, do replay e dos eventos, e antes de
   publicar o quadro: o que o script muda já aparece no quadro daquele passo. Com o jogo parado, a thread de
   simulação roda o mesmo ponto só para carga, recarga, parada e eventos avulsos; não há tick.
2. **Ordem:** eventos na ordem em que saíram e, por último, o tick do passo. Em cada evento, os scripts por
   `Order` e, no empate, pelo nome.
3. **Um tick por passo**, enquanto os scripts couberem no orçamento do passo (§4). O passo só termina depois deles.
4. **Engine em mãos:** durante o ponto fixo, as chamadas daquela thread usam a engine já travada. Nenhum
   outro cliente entra no meio. Chamada de outra thread (`Task.Run`) espera a trava, com prazo.
5. **Replay:** tudo que o script muda entra como `InputEvent` gravado no passo. A reprodução não roda
   scripts: aplica as entradas e dá o mesmo hash.
   A thread não é do Tokio: função da tabela não usa `spawn_blocking`, `sleep` nem `timeout` (um teste chama todas).
   **Salvar** é em duas partes: a cópia do mundo na hora, com a engine em mãos, e o disco depois. `SaveAsync` em C# deixa o
   disco para outra thread; `Save`, e `Snapshots.Save` em Lua e TypeScript, esperam por ele. As gravações saem na ordem
   dos pedidos, e listar, carregar ou fechar o jogo espera as pendentes.
6. **Avançar passo de dentro de um script** não aninha: os eventos desses passos chegam no próximo ponto fixo.

## 4. Erros e tempo

- Exceção de script: registrada com arquivo e linha; o jogo e os outros scripts seguem.
- **De N em N passos**: `[Script("radar", Every = 4)]`, ou `every = 4` em Lua e TypeScript. O tick roda nos passos em que
  `(passo + fase) % N == 0`; a fase vem da ordem de execução entre os scripts com o mesmo N, para não caírem todos no
  mesmo passo. O `dt` traz o tempo de todos os passos desde a última vez. Eventos chegam sempre. Não vale para crítico.
- **Quando o relógio decide**: só com o jogo tocando em tempo real no ritmo adaptativo. No ritmo fixo e no passo dado à
  mão (testes, partidas automáticas, `--passo-fixo`, MCP) nada é adiado, e o resultado é o mesmo em qualquer máquina. O
  tempo medido ali só gera aviso. No tempo real, o passo em que um script adiado age varia com a máquina; o replay não,
  porque grava o que ele mudou.
- **Jogo parado**: o motor continua sendo chamado para eventos e recarga. Tick, mesmo o adiado, só dentro de um passo.
  Os eventos que chegam ali são os da engine, como `game.stop` na pausa. O que é disparado no mundo (`fire_event`) é
  entrada gravada e sai no passo seguinte.
- **Orçamento por passo**, em tempo real, para todos os scripts juntos: 25% do passo, de 2 a 4 ms (`orcamento_ms` fixa
  outro valor).
  1. Críticos primeiro, sem esperar o orçamento: `[Script("volante", Priority = ScriptPriority.Critical)]`, ou
     `priority = "critical"` em Lua e TypeScript. Rodam em todo passo.
  2. Depois os eventos dos outros, na ordem em que saíram, e por fim os ticks deles.
  3. Passou do orçamento, o resto fica para o passo seguinte. Evento não se perde nem troca de ordem. Ticks adiados viram
     um só, com o `dt` somado, e quem mais esperou vai primeiro.
  4. Pelo menos uma chamada não crítica roda em todo passo. O pior caso é o orçamento mais uma chamada.
  Adiar em mais de um de cada dez passos sai no log, com os nomes.
- **Script pesado**: passou de 2 ms em um de cada dez ticks, sai no log com nome e ms, no máximo uma vez a cada 5 s por
  script, e aparece no painel de desempenho (F3) enquanto pesar.
- **Tempo máximo por chamada**: 50 ms (`tempo_maximo_ms`) em `OnTick` e `OnEvent`; 500 ms na carga, na recarga, na parada
  e na primeira chamada demorada de `OnTick` ou `OnEvent`: costuma ser a estreia de um caminho do código, que o .NET
  compila na hora. Depois dela, as 600 seguintes têm o teto curto. Conta a CPU gasta. O tempo
  dentro da engine não conta. Quem não recebe CPU só estoura em 10 vezes o limite de relógio.
- Três estouros seguidos desligam aquele script até a próxima recarga.
- **Tempo perdido**: o `OnTick` interrompido leva consigo o `dt` que recebeu, inclusive o que juntou de ticks adiados. Ele
  não volta no tick seguinte: um passo enorme quebraria o script que já estava com dificuldade. O aviso do log diz quanto
  foi, e o contexto traz a soma desde o último tick completo, em segundos: `ctx.LostTime` no C#, `ctx.lostTime` em Lua e
  TypeScript. Zera depois do primeiro tick que chega ao fim. Quem conta tempo certo (cronômetro, cooldown) soma os dois.
- Script que passa de 2 ms em um de cada dez ticks sai no log com o nome. O tempo dos scripts é a fase `scripts` do perfil do
  passo e vai em `SimMetrics` (`scripts_ms`, `scripts_mean_ms`, `scripts_max_ms`).

| | Laço infinito | Recursão infinita | O que não dá para conter |
| --- | --- | --- | --- |
| C# | interrompido (verificação posta no IL) | exceção, pelo mesmo meio | espera sem fim (`Sleep`, `Wait`), código nativo, `Environment.FailFast` |
| Lua | interrompido | erro da linguagem | nada conhecido |
| TypeScript | interrompido | erro da linguagem | nada conhecido |

Lua e TypeScript não têm acesso a disco nem a rede. C# tem tudo que o .NET oferece, como antes.

## 5. Interface em Rust

```rust
// crate `api`, módulo `scripts`
pub trait MotorDeScripts: Send {
    fn nome(&self) -> String;
    /// Ponto fixo, com a engine em mãos.
    fn rodar(&mut self, eventos: &[EngineEvent], orcamento: Duration);
    /// Chama a parada dos scripts e solta tudo, com a engine em mãos.
    fn parar(&mut self);
}
pub struct Ambiente { pub linguagem: Linguagem, pub projeto: PathBuf, pub pasta: PathBuf,
                      pub tempo_maximo: Duration, pub orcamento: Option<Duration>, pub chamadas: Chamadas }
pub type Fabrica = fn(Ambiente) -> Result<Box<dyn MotorDeScripts>, String>;
pub fn registrar_fabrica(f: Fabrica);

impl Chamadas {
    pub fn metodo(nome: &str) -> Option<usize>;                 // "Entities.Get"
    pub fn chamar(&self, metodo: usize, pedido: &[u8]) -> Result<Vec<u8>, Falha>;
    pub fn relatar(&self, s: ScriptStatus);
    pub fn acordar(&self);                                       // pede um ponto fixo com o jogo parado
}
```

- O crate `scripts` implementa as três linguagens e depende de `api`; quem abre jogo chama
  `scripts::registrar()` uma vez no `main`.
- `EngineHandle::iniciar_scripts(pasta: Option<&Path>)` liga (sem precisar do servidor gRPC);
  `EngineHandle::esperar_scripts(prazo)` espera a primeira carga; fechar a engine para os scripts.
- `EVENGIA_SCRIPTS=processo` ou `ScriptHostMode::Exe` volta ao host C# separado, por gRPC.

## 6. C# por hostfxr

- O `evengia-scripthost.dll` (o mesmo de antes) é carregado no processo; instalação autocontida ou o .NET 10
  da máquina. O .NET sobe uma vez por processo e serve quantas engines forem abertas.
- Troca com o jogo aberto, diagnósticos, `--check` e `--compilar` continuam. A compilação roda fora da
  thread de simulação; a troca acontece no ponto fixo.
- Jogo exportado: `jogo.scripts.dll` já com as verificações, sem Roslyn e sem abrir porta.
