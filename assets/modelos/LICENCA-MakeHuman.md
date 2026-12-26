# Malha base do humano — MakeHuman (CC0 1.0)

`humano_base.evhm` é a malha base do MakeHuman convertida para o formato da engine
(`bodies::HumanBase`: cabeçalho `EVHM`, versão 1, postcard + zstd).

## Origem

- Repositório: <https://github.com/makehumancommunity/makehuman>
- Commit: `a8bc2d54ff0ac92e78ff71431b1023eda42bf482` (master de 26/06/2024)
- Arquivos usados (pasta `makehuman/data`):
  - `3dobjs/base.obj` — malha base `hm08` (só o grupo `body`: 13 380 vértices, 13 378
    quadriláteros, sem arestas de borda; os auxiliares — roupa justa, saia, cabelo, dentes,
    língua, cílios, cubos das articulações — ficam de fora; os auxiliares dos olhos só dão o
    centro e o raio das esferas dos olhos);
  - `rigs/default.mhskel` — esqueleto padrão (163 ossos; as posições das articulações saem da
    média dos vértices listados);
  - `rigs/default_weights.mhw` — pesos de skin do esqueleto padrão;
  - `targets/macrodetails/universal-{female,male}-{child,young,old}-{min,average,max}muscle-{min,average,max}weight.target`
    e `targets/macrodetails/{african,asian,caucasian}-{female,male}-{child,young,old}.target`
    (66 alvos não vazios).

## Licença

Os assets do MakeHuman (malha base, proxies, alvos e modificadores, esqueletos, pesos, texturas,
roupas, poses) são distribuídos sob **Creative Commons CC0 1.0 Universal**, conforme
`LICENSE.md` (seção C, "The license for the bundled assets") e `LICENSE.ASSETS.md` do mesmo
repositório e commit. Os cabeçalhos de `base.obj`, `default.mhskel` e `default_weights.mhw`
também declaram CC0 (copyright original de Data Collection AB, Joel Palmius e Jonas Hauquier,
2020/2021). O código do MakeHuman (AGPL) não é usado: só os dados.

## Como regenerar

```sh
B=https://raw.githubusercontent.com/makehumancommunity/makehuman/a8bc2d54ff0ac92e78ff71431b1023eda42bf482/makehuman/data
mkdir -p mh/targets && cd mh
curl -o base.obj $B/3dobjs/base.obj
curl -o default.mhskel $B/rigs/default.mhskel
curl -o default_weights.mhw $B/rigs/default_weights.mhw
for r in african asian caucasian; do for g in female male; do for a in young old child; do
  curl -o targets/$r-$g-$a.target $B/targets/macrodetails/$r-$g-$a.target; done; done; done
for g in female male; do for a in young old child; do for m in minmuscle averagemuscle maxmuscle; do
  for w in minweight averageweight maxweight; do
    curl -o targets/universal-$g-$a-$m-$w.target $B/targets/macrodetails/universal-$g-$a-$m-$w.target
  done; done; done; done
cd ..
cargo run -p import --example converter_makehuman --release -- mh
```

## Conversão (`import::makehuman`)

- Decímetros → metros; eixos iguais aos da engine (Y para cima, frente +Z, esquerda +X).
- Os 163 ossos do MakeHuman são somados nos 17 do humanoide do gerador (`pelvis`, `spine_01`,
  `spine_02`, `neck_01`, `head`, `upperarm/lowerarm/hand_l|r`, `thigh/calf/foot_l|r`):
  `root`/`spine05`/`pelvis.*` → `pelvis`; `spine04`/`spine03` → `spine_01`;
  `spine02`/`spine01`/`clavicle.*`/`breast.*`/`shoulder01.*` → `spine_02`; `neck01..03` →
  `neck_01`; `head` e todo o rosto → `head`; `upperarm01/02` → `upperarm`; `lowerarm01/02` →
  `lowerarm`; `wrist` e dedos → `hand`; `upperleg01/02` → `thigh`; `lowerleg01/02` → `calf`;
  `foot` e dedos do pé → `foot`. Ficam os quatro maiores pesos por vértice (unorm16).
- Marcos anatômicos (pelve, C7, base do crânio, topo, sola, olhos, ombro, cotovelo, punho,
  ponta da mão, quadril, joelho, tornozelo, calcanhar, ponta do pé) para o ajuste ao esqueleto.
- Alvos esparsos quantizados em 20 µm (i16).

## Modificadores aplicados na engine (`bodies::skin::humano`)

| `.mhm` / `BodyParams` | Como entra na malha |
| --- | --- |
| Gênero (`proportions["gender"]`) | alvos macro (feminino/masculino) |
| Idade (`age`) | alvos macro (criança/jovem/idoso) + proporções do esqueleto do gerador (cabeça maior, pernas mais curtas) |
| Peso (IMC = `mass / height²`) | alvos macro (min/médio/max peso) |
| Músculo (`muscle_strength`) | alvos macro (min/médio/max músculo) |
| Etnia (`african`, `asian`, `caucasian`) | alvos de etnia + tom de pele |
| Altura (`height`) | escala por osso (cada trecho da malha vai para o osso do esqueleto) |
| Proporções (`leg_length`, `arm_length`, `torso_length`, `shoulder_width`, `hip_width`, `head_size`, `foot_length`) | escala por osso: comprimento de cada trecho pelo do osso; larguras do tronco por `hip_width` e pela largura dos ombros |
