# Vale das Eras (critério de pronto da v1.0)

"Um mundo acelerado por 100 anos simulados, aberto em três pontos da linha do tempo." Um vale de
128 × 128 m com terreno gerado, lago, árvores, uma vila (prefabs `casa` e `acampamento`, citados
pelo nome), aldeões, cervos e lebres (corpos com espécie: no nível agregado viram população) e
chuva levada pelo vento.

| Lugar | O que acontece ali |
| --- | --- |
| Vila | terreiro de terra batida em partículas: cava-se, e encharcado vira lama (`materiais/terra_batida.material.ron`, `regras/terreiro.rules.ron`) |
| Lago, ao sul | raso nas beiras e com 2,4 m no meio; o visitante só se afoga onde não dá pé |

Dá para andar pelo vale com o visitante, um personagem híbrido com animação (câmera `cam_visitante`). Os
aldeões, em pé pela marcha animada, os cervos e as lebres continuam corpos simulados de propósito: é a espécie
deles que vira população no nível agregado e atravessa as eras. A roupa e o rosto dos três aldeões são só desenho
(`aparencia`, modelos de `assets/pessoas`): quem anda, cai e se machuca é o corpo simulado. Eles custam mais por
passo; a meta de 60 fps vale para a vista longe da vila, onde ficam agregados.

## Acelerar e reabrir

- No editor: painel da linha do tempo → eras (avançar N anos, gravar, reabrir).
- Na linha de comando: `evengia eras --anos 50 --snapshot ano_050` (na pasta do projeto).
- Pela API: `Engine::fast_forward(50.0, Some("ano_050"))` e `Engine::open_era("ano_050")`.

As eras ficam em `.evengia/eras/` (um snapshot por era + `timeline.ron`).

Reabrir uma era respeita os níveis de detalhe do foco (a câmera da vila): o mundo reaberto vem
todo agregado e as regiões perto do foco voltam aos poucos (no máximo 4 sobem de nível por passo,
as mais perto primeiro). A água e a biomassa que o agregado juntou em décadas voltam como no
máximo 4 mil partículas soltas por região (maiores, com a mesma massa), em vez de centenas de
milhares de grãos e gotas do tamanho original.

## Verificar sem janela

```
cargo run -p exemplos-verif --release --example verificar_projetos -- eras
```

Roda 2 s, confere que os aldeões ficam em pé no terreiro, grava a era do ano 0, acelera 50 + 50 anos (gravando
os anos 50 e 100) e reabre cada uma
das três eras numa engine nova, mostrando o relógio, as regiões dos níveis de detalhe, a biomassa,
a água e a população.
