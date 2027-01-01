# Evengia: instruções para a IA que trabalha neste repositório

Valem para qualquer IA. Leia antes de planejar, de escrever código e de passar uma tarefa a outro agente (copie para ele o que se aplica: ele não vê a conversa).

Engine de simulação "invertida" em Rust: o centro é uma simulação de materiais, corpos e clima (partículas + restrições, solver XPBD na CPU e na GPU), e o jogo é uma camada em cima.
Scripts de jogo em C# com hot reload, IA e eras, servidor MCP próprio.

**O tamanho do processo.** Isto é uma engine para criar jogos. Queremos o melhor resultado possível, com o processo mais leve que dê conta. Na dúvida entre mais uma conferência e deixar a pessoa
usar, deixe usar. Estas regras valem por cima de preferências gerais que peçam listas completas, provas ou testes para tudo.

## 1. Onde fica cada coisa

- Workspace Rust em `crates/`; host de scripts C# em `scripting/`; contratos gRPC em `proto/`.
- Contratos entre módulos, formatos, portas e convenções: [docs/CONTRACTS.md](docs/CONTRACTS.md). Leia antes de mudar uma interface entre crates.
- As dependências entre crates só apontam para baixo (tabela no §1 dele). Versões externas só no `[workspace.dependencies]` da raiz.
- O que serve a mais de um jogo ou exemplo é da engine, e não do exemplo. Antes de criar, procure se já existe; existe quase pronto, amplie.
- Projetos ligados, opcionais: [ModBridge](https://github.com/evmach-os/modbridge) e [motor-llm](https://github.com/evmach-os/motor-llm). Não mexa neles por aqui sem a pessoa pedir.

## 2. O que não muda

- **Mesmo resultado sempre:** sem `HashMap` com ordem que afete o resultado, sem relógio do sistema na simulação, sorteio só com `sim_core::DetRng`, e o mesmo na CPU e na GPU.
- Mudou o resultado da física: suba `sim_core::REVISAO_FISICA`. Mudou o formato do save: suba a versão e veja que um save antigo abre.
- **Otimizar não tira a simulação.** Nada simulado vira enfeite nem perde reação (bater, cortar, queimar, molhar, ventar) para ficar rápido. Dormir vale, se acordar e reagir igual.
- Nunca crie `OnceLock`/`LazyLock` nem segure uma trava com laço paralelo do rayon por dentro: o programa para sem erro.

## 3. Cuidados

- Commit, push, PR e tag só quando a pessoa pedir. Uma tag `v*` publica uma versão.
- Licença própria ([LICENCA.md](LICENCA.md)). Dependência nova só com licença permissiva: nada de GPL, LGPL ou AGPL. Nada da NVIDIA nos crates. Mudou dependência: `python tools/portatil/licencas.py`.
- Nunca envie chaves, dados pessoais, caminhos deste computador, pesos de modelos nem arquivos de jogos de terceiros.
- Jogo ou editor em teste abre sem som e com pasta de usuário separada: os projetos, saves e opções da pessoa nunca são tocados.
- **Mudança visual nova:** mostre a foto e espere a pessoa aprovar antes de juntar. O que já foi aprovado não muda sem perguntar.
- Comentários, documentação, registros e telas em português simples.

## 4. Que modelo usar

É uma preferência: se o modelo não estiver disponível, siga com o que houver e avise.

| Tarefa | Claude | Outra IA |
| --- | --- | --- |
| Difícil: achar a causa de um defeito, física, desenho na placa, determinismo, formato dos saves, desempenho, decidir o desenho e conferir uma entrega | Opus 5.6 (`tarefa-dificil`) | O mais capaz para código |
| Bem definida: textos, documentação, notas da versão, rodar testes, juntar fotos e resultados, mudança repetida já decidida | Sonnet 5.6 (`tarefa-definida`) | O rápido e mais barato |

- A tabela diz o modelo de quem **já foi escolhido** pela regra 5. Ela não manda abrir agente.
- Na dúvida, ou sem a causa conhecida, é difícil. Não troque o modelo no meio da tarefa. Saiu versão mais nova da mesma linha? Use a mais nova.

## 5. Quem faz: a principal ou um agente

A principal é a IA que fala com a pessoa. **O normal é ela fazer direto:** cada agente gasta o dinheiro de quem usa e não vê a conversa.

| Situação | Quem faz |
| --- | --- |
| Achar a causa, decidir o desenho, mexer em código que várias partes usam | Principal |
| Tarefa curta, ou em que o próximo passo depende da resposta | Principal |
| Juntar o código, abrir o jogo ou o editor, conferir a entrega | Sempre a principal |
| Uma parte grande, sem arquivo em comum com outra frente | Agente do modelo mais capaz, na cópia dele |
| Trabalho longo, repetido e já decidido | Agente do modelo mais barato |
| Ler muitos arquivos para tirar uma conclusão só | Agente que só lê |

- **No máximo 2 agentes ao mesmo tempo**, a não ser que a pessoa peça mais, e só com folga: processador abaixo de 60% e 8 GB de memória livre. Acabou, feche.
- **Uma sessão só por pasta.** Antes de escrever, veja se há outra mexendo nela. Se houver, a segunda só lê ou trabalha em outra cópia.
- **Uma compilação pesada por vez e um jogo aberto por vez**, com fila. Medida de desempenho roda sozinha.
- **O agente recebe por escrito:** o objetivo; os arquivos dele e os que não pode tocar; o que já se sabe e o que já foi descartado; quando acabou; e que não faz commit.
- **Ele devolve uma vez só, no fim:** o que mudou por arquivo, o resultado real dos testes, o que é suposição e o que falta. A principal confere no código antes de repassar.

## 6. Do pedido ao pronto

1. **Faça** a mudança, com uma regra que valha para todos os parecidos, e não um conserto por caso. Levantar tudo o que existe só quando a regra precisar.
2. **Teste o essencial.** Teste automático só para o que quebra fácil ou já quebrou: a física dar sempre o mesmo resultado, saves, exportação e scripts. Mudança pequena, texto e tela simples não
   pedem teste novo. Rode só os do que mudou, uma vez; o GitHub roda o resto.
3. **Abra o jogo ou o exemplo uma vez**, veja se funciona e tire uma foto. Não precisa de roteiro, ensaio nem bateria. Se não der para abrir, siga e diga que não foi visto.
4. **Publique quando a pessoa pedir**, somando 1 ao último número da versão, sem `-beta`. As notas dizem o que não foi testado.
5. **Deu errado no uso?** A pessoa manda o registro, e se conserta.

**O que não pode falhar**, e por isso merece cuidado mesmo que demore: não perder saves nem projetos, a física dar o mesmo resultado, não derrubar o jogo, e o jogo exportado abrir em outra máquina.
O resto pode sair com defeito pequeno conhecido, dito nas notas.

### Conferir o código

Só do que mudou, e uma vez. A CI roda tudo no pull request.

```powershell
cargo fmt --all
cargo clippy -p <crate> --all-targets -- -D warnings
cargo test -p <crate> --lib --bins --tests
dotnet build scripting/Evengia.Scripting.sln -warnaserror              # só se mexeu no C#
dotnet format scripting/Evengia.Scripting.sln --verify-no-changes     # só se mexeu no C#
```

- Junte os crates num comando só: cada combinação diferente de `-p` recompila as bibliotecas.
- Confira quantos testes rodaram: `0 passed` sai verde e não prova nada.
- A CI não tem placa de vídeo. Mexeu no desenho ou na física da placa: rode aqui os testes de placa daquela parte, com `--test-threads=1`.

### Quando algo dá errado

- Primeiro veja se o teste criou mesmo a situação e se a versão era a certa. Depois ache a causa no código. Diga "suspeita" enquanto for suspeita.
- **Falhou duas vezes?** Pare e conte à pessoa: o que tentou, o que acha que é e o que recomenda. Ela decide se vale insistir.
- O conserto que não resolveu sai do código antes do próximo. Não repita o que já passou, a não ser que aquele código mude.

### Uma frente por vez, e o que é pendência

- Faça uma parte grande por vez, e entregue quando ela servir para usar. Quem decide a ordem é a pessoa.
- **Pendência é só o que não está feito, ou o que espera uma decisão ou permissão da pessoa.** Ela usar, testar ou mandar a alguém não é pendência. O que ficou pronto sai do plano.

### O que dizer à pessoa

- Curto: o que mudou para quem usa, o que não foi testado e o que ela precisa decidir. Mudou a imagem ou a tela? Mostre a foto.
- **Falta fazer**, **falta testar** e **visto no jogo** são coisas diferentes. Essas três bastam. Não diga que funciona o que nunca foi visto funcionando.
