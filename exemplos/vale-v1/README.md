# Vale do critério v1.0

"Uma cena 3D com terreno, árvores, rio, chuva, vento e fogo interagindo sem nada programado caso
a caso." A cena `cenas/vale.scene.ron` não tem regra de jogo nenhuma: só o terreno (mapa de alturas
com o canal do rio entre dois terraços), os materiais (capim seco, árvores, terra solta) e as
fontes e condições de clima — uma nascente na cabeceira do rio, uma nuvem de tempestade parada
sobre a metade leste, o vento predominante de oeste com rajadas, uma rajada regional no fim do vale
e um ponto de ignição no capim aos 3 s.

O que acontece, só pela simulação e pelas regras de transição da biblioteca de materiais: o capim
pega fogo e a frente avança no sentido do vento (cerca de 10–20 cm/s a favor, poucos cm/s contra);
a chama deitada pelo vento e a coluna de gases quentes pré-aquecem o capim à frente e secam as copas
das árvores vivas em cima do capim queimando (folhas e galhos finos acendem quando o fogo embaixo é
forte e dura; o tronco verde demora e queima devagar); a fumaça quente sobe e é levada para leste; a chuva encharca o capim e as árvores da metade leste (e o fogo não passa dali);
o rio corre canal abaixo e sai pela borda; o canteiro de terra do terraço sul vira lama.

## Ver

```
evengia-editor --projeto exemplos/vale-v1
```

Um visitante (personagem híbrido com animação) pode andar pela cena: ative a câmera `cam_visitante`. Ele
não tem regra nenhuma; só colide com o que encontra. Meta: 60 fps.

Câmeras: `cam_vale` (vista geral), `cam_fogo` (fixa olhando o carvalho do norte), `cam_orbita`.
No editor, as visualizações de temperatura, umidade e vento mostram o que está acontecendo.

## Verificar sem janela

```
cargo run -p exemplos-verif --release --example verificar_projetos -- vale-v1
```

Roda 40 s simulados e mede: quando a combustão começou, até onde a frente de fogo chegou, quanto
capim virou cinza e brasa, para onde a fumaça foi, a umidade do capim nos dois lados, a água no
canal (e a velocidade dela) e a lama no canteiro.
