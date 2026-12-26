# Humano anda (critério de pronto da v1.0)

"Um humano importado do MPFB com músculos do OpenSim, andando por controlador treinado."

| Arquivo | O que é |
| --- | --- |
| `assets/humano.mhm` | personagem do MPFB/MakeHuman (altura, massa, proporções, carne) |
| `assets/humano_corpo.osim` | modelo do OpenSim: pelve, pernas e tronco com 14 músculos de Thelen (do gait2392 2D) |
| `assets/pessoas/joao.gltf` | o João: modelo com roupa que veste os dois corpos (chave `aparencia`; só desenho). Vem de `templates/ferramentas/gente`; origem e licença em `assets/procedencia.ron` |
| `politicas/humano.onnx` | política treinada (rede de 32 neurônios que modula o padrão de marcha de duas pernas) |
| `cenas/humano.scene.ron` | a cena: o `humano` (`{"osim": ..., "mhm": ...}`, controlador `ia:politicas/humano.onnx`), o mesmo personagem só do MPFB em pé ao lado, marcos a cada 2 m e três câmeras (terceira pessoa, cabeça, lado) |

> **Corpo simulado, não personagem de jogo.** O humano é um corpo de partículas com ossos, ligamentos e
> músculos: nenhuma animação é tocada, e ele cai. Isso é caro (16 subpassos). Para um jogo, use
> personagem híbrido, como em `fase-3d` e nos modelos de `templates/jogos/`.

> **Estágio alpha; critério pendente.** O treino de locomoção foi adiado: a política atual
> (`politicas/humano.onnx`, gravada com ajuda externa 1,0 no treino) dá alguns passos e cai: na
> verificação o humano avança 0,7 m e tomba em 1,4 s (a meta é pelo menos 1 m em pé, e a conferência
> reprova até haver um treino novo). O personagem só do MPFB fica em pé. A cena roda com o controlador disponível; para retomar o treino, veja abaixo e
> [docs/IA-LOCOMOCAO.md](../../docs/IA-LOCOMOCAO.md).

## Rodar

Como na criatura, a política é executada pela extensão de políticas do crate `agents`
(`agents::politicas::PolicyExtension`); sem ela, o corpo fica em pé esperando excitações.

```
cargo run -p exemplos-verif --release --example verificar_projetos -- humano
```

valida o projeto, confere que o corpo tem os músculos do OpenSim na altura e massa do MPFB e mede
quanto o humano anda para a frente antes de tombar, e quando tomba (o que desliza no chão depois da
queda não conta).

## Retomar o treino

```
cargo run -p agents --release --example humano_anda -- [gerações] [segundos] [--retomar]
```

Neuroevolução com currículo: fase 1 só a modulação do padrão de marcha em malha aberta; fase 2 a
rede inteira, com realimentação; a ajuda externa na orientação da pelve começa em 1 e cai a cada
vez que o melhor indivíduo anda a meta sem cair (o modelo do OpenSim é sagital, sem abdução do
quadril: sem nenhuma ajuda ele não se equilibra de lado, e o relatório do treino diz quanto de
ajuda restou). A saída vai para `<pasta de build do cargo>/politicas/humano.onnx` (com
`CARGO_TARGET_DIR=target/a-ai`, `target/a-ai/politicas/`); copie para `politicas/` deste projeto.
O treino usa este mesmo corpo (`humano_corpo.osim` + `humano.mhm`, seed 1): mudar o corpo exige
treinar de novo.

Blender, MPFB e OpenSim não são necessários para abrir o projeto: os arquivos exportados estão em
`assets/` e a engine importa e guarda o resultado no cache (`.evengia/cache/`).
