# Ray tracing, path tracing e DLSS

Projeto ainda não implementado: opções no menu do jogo, **desligadas por padrão**; raios só em placa compatível;
DLSS disponível quando as DLLs estiverem na pasta do jogo.

## 1. Modos

| Opção (menu Vídeo) | Valores | Padrão |
| --- | --- | --- |
| Traçado de raios | Desligado · Sombras · Sombras e reflexos · Completo (mais luz indireta) · Path tracing | Desligado |
| DLSS | Desligado · Qualidade · Equilibrado · Desempenho · Ultra desempenho · DLAA | Desligado |
| Reconstrução de raios (DLSS) | Desligada · Ligada (só com raios) | Desligada |

- Nada muda para quem não liga: o caminho atual continua sendo o normal, o testado e o da meta de 60 fps.
- Opção indisponível aparece apagada **com o motivo**: "esta placa não tem núcleos de raios", "falta
  `nvngx_dlss.dll` na pasta do jogo", "driver antigo", "só com Vulkan".
- Ligar um modo mostra aviso de custo, aplica na hora ou pede reinício (troca de API gráfica) e volta sozinho se
  a pessoa não confirmar em 15 s ou se o jogo cair ao abrir.

## 2. Hardware

- Raios exigem `EXPERIMENTAL_RAY_QUERY` **e** núcleos de raios de verdade. GTX (inclusive a 1660 Super) não entra,
  mesmo que o driver emule. RTX, Radeon RX 6000 ou mais nova e Arc podem usar raios.
- Path tracing exige também passar num teste curto da própria placa (raios por segundo na cena de prova), com o
  resultado guardado por placa e driver.
- DLSS exige RTX, Vulkan e a DLL. Outras placas usam a reconstrução temporal própria da engine, que serve de base
  aos dois e fica disponível em qualquer placa.

## 3. Técnica

- `wgpu` 30, consultas de raio em compute (`EXPERIMENTAL_RAY_QUERY`), Vulkan e DX12. Estruturas: uma por malha,
  refeita só quando deforma; pele, líquidos e amassados com atualização por orçamento; cena refeita por quadro.
- Base comum, útil também sem raios: vetores de movimento de tudo (malha, pele, roda, partícula, líquido),
  tremor de amostragem, profundidade, exposição e máscara de partículas. A opção temporal própria sai daqui.
- Sombras, reflexos e luz indireta com poucos raios por pixel e filtro temporal próprio. Path tracing: até 4
  rebates, amostragem direta das luzes, acumulação com a câmera parada (também para fotos) e filtro.
- DLSS pelo crate `dlss_wgpu` 6.0.1 (só Vulkan, SDK 310.9.1, `wgpu` 30), dentro do complemento `evengia-dlss.dll`.
  Interface e HUD sempre na resolução final.
- Simulação e render dividem o dispositivo: o contexto do solver tem de funcionar igual em Vulkan.

## 4. DLLs e licença

- A engine **não traz** DLL da NVIDIA. Procura `nvngx_dlss.dll` e `nvngx_dlssd.dll` ao lado do executável; confere a
  assinatura digital da NVIDIA antes de carregar e recusa arquivo sem ela.
- Exportar: o Studio só copia as DLLs se o autor as indicar, junto com a licença delas, e avisa das condições.
  Sem DLL, o jogo funciona igual, com a opção apagada.
- **Peça separada, para o código da engine poder ser publicado:** nada da NVIDIA entra na engine nem nos crates
  dela. O DLSS fica num complemento próprio, `evengia-dlss.dll`, em repositório e licença à parte, carregado em
  tempo de execução por uma interface C pequena e genérica ("reconstrutor de imagem"), que serve a qualquer
  fornecedor. Sem o complemento, a engine compila, testa e funciona por inteiro.
- Só o complemento precisa do SDK da NVIDIA (licença aceita por uma pessoa), do Vulkan SDK e do clang. Ele não leva
  código da engine além do cabeçalho da interface, que tem licença permissiva.
- Jogo que usa DLSS: marca e créditos da NVIDIA na abertura e aviso à NVIDIA antes do lançamento comercial. O
  exportador lembra disso.

## 5. Provas

- Em cada modo: os cinco modelos e os jogos de exemplo, sem erro, com print comparado ao normal; troca de modo com
  o jogo aberto; tabela de fps e p99 em 1080p, 1440p e 4K na RTX 3080 Ti.
- Na GTX 1660 Super: opções apagadas, com o motivo, e nenhum custo.
- Sem DLL, com DLL sem assinatura e com DLL antiga: mensagem certa, sem queda.
- Desligado: mesma imagem e mesmo tempo de antes (diferença até 1%).

## 6. Donos

`render`: base temporal, raios, path tracing, DLSS. `ferramentas`: menu, detecção, editor, MCP, exportação.
`jogo`: textos e opções nos modelos. Depois dos consertos de imagem em curso.
