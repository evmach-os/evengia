# Vale da Nascente (fase 3D)

Entrega da Fase 6 no modo 3D e critério de pronto ("uma fase 3D completa, com objetivos,
vitória, derrota, roteiro e save"; "câmera da cabeça, terceira pessoa e fixa olhando alvo
funcionando na mesma cena"). O Bento — personagem híbrido, com
esqueleto e animação sobre uma cápsula que sente o terreno e a água — junta as três sementes do viveiro da Iara dos dois lados de um córrego e planta antes
da cheia. O terreno é gerado, o córrego nasce ao norte e desce até um remanso fundo, e a chuva na
cabeceira engrossa a água.

## Jogar

```
evengia-runtime --projeto exemplos/fase-3d
```

| Ação | Teclado | Controle |
| --- | --- | --- |
| andar | W/A/S/D | alavanca esquerda |
| olhar | mouse | alavanca direita |
| pular / correr | Espaço / Shift esquerdo | A / L3 |
| interagir (falar, pegar, plantar) | E | X (oeste) |
| assobiar para a Iara (ação extra da fase) | Q | RB |
| inventário / pausa (salvar, carregar) | I / Esc | Select / Start |

F5 salva e F9 carrega o save mais recente. As teclas também aparecem na pausa.

O vau, marcado com pedras e estacas de pano, tem uns 0,3 m de água; o resto do córrego vai até a cintura e
o remanso passa de 2 m. Onde dá pé ninguém se afoga. No remanso o Bento nada; depois de 5 s o redemoinho o
puxa para baixo até ele nadar para fora, e só 7 s seguidos com a cabeça debaixo d'água, com dois avisos,
afogam. Afogar três vezes, ou a cheia (8 min), é derrota.

## Arquivos

`cenas/vale.scene.ron` (cena e regras, comentada), `ui/*.ui.ron`, `audio/`, `controles.ron`,
`scripts/IaraAcompanha.cs` (a Iara segue o Bento pela navegação e atende ao assobio).

## Verificar sem janela

```
cargo run -p exemplos-verif --release --example verificar_projetos -- fase-3d
```

Valida tudo e joga em quatro partidas: (1) o roteiro de abertura, as câmeras, a navegação do Bento e o
save (gravar, carregar, comparar o hash do estado); (2) a rota inteira até a vitória pelo roteiro de
ações (navegação `andar_ate` até cada ponto, `interagir`, escolhas do diálogo), com a Iara seguindo o
Bento depois da conversa, como o script C#; (3) as profundidades, 15 s parado no
córrego sem se afogar e uma entrada curta no remanso; (4) a derrota, ficando no remanso.

Meta: 60 fps, sem corpo articulado na cena. Corpos com músculos e carne estão nos projetos `criatura` e
`humano`.
