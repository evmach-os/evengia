# Criar um jogo na Evengia

## Fluxo

1. **Situe-se.** `projeto_info`, `cena_ler`, `mcp_permissoes`. Se algo pede confirmação, o usuário responde no
   editor; no modo autônomo, que só ele liga, quase nada pede. Sem editor aberto, o que pede confirmação é recusado:
   a mensagem diz o que ele precisa fazer. Passe-a a ele e espere.
2. **Parta de um modelo.** `modelos_de_jogo` lista; com `nome`, traz o roteiro de como estender aquele modelo.
   `projeto_criar` numa pasta ainda sem projeto cria nela, ou numa subpasta nova (`pasta`), sem pedir confirmação e
   sem trocar arquivo nenhum. Com um projeto aberto, pede: com `modelo` e sem `pasta`, aplica o modelo nele; com
   `pasta`, cria outro, e `projeto_abrir` troca para ele.
3. **Cenário.** `cena_nova` ou `cena_carregar`; objetos, personagens e veículos entram por
   `modelo_colocar`; imagens por `sprite_colocar`; efeitos por `emissor_criar`; terreno, árvores e rochas têm geradores. Muitas mudanças
   juntas: um `cena_aplicar_ops` só. Repetidos: `prefab_criar` e `prefab_colocar`. Olhe com `print`.
   Antes de usar formas simples, veja o que já vem pronto: `kit_listar` mostra personagens que andam, plantas, rochas,
   casas, objetos, veículos, céus e luzes; com `categoria` e `fotos: true`, em imagem. `modelo_colocar` com `modelo: "kit:aventureiro"` traz a peça.
   O jogo começa na `cena_inicial` de `projeto.evengia.ron`: ponha a sua ali (`arquivo_editar`).
4. **Jogo.** `jogo_pronto` põe inimigo que patrulha e ataca, aliado, porta, música e contador na tela. `jogo_elemento` (objetivos, diálogos, checkpoints, vitória, derrota), `jogo_regra`, `jogo_variavel`. Telas:
   `ui_escrever`. C# em `scripts/*.cs` por `arquivo_escrever`, só para o que a regra não faz. O script continua vivo
   quando a fase recomeça: guarde o que é da partida em variáveis (`ctx.Vars`), não em campos da classe.
5. **Assets.** `blender_executar` modela, anima, assa texturas e desenha sprites (`render.imagem`). `som_sintetizar`
   cria som e música a partir de notas; `som_conferir` mostra o resultado em números e imagem. `asset_imagem`,
   `asset_3d`, `asset_voz`, `asset_musica` e `asset_som` usam o motor-llm. `asset_importar` traz um arquivo pronto. As
   longas devolvem uma tarefa: `tarefa_estado` com `esperar_s` até concluir.
6. **Confira.** `projeto_validar` com `scripts: true`, e `cena_salvar`.
7. **Jogue de verdade.** `jogo_abrir` abre a janela do jogo, que lê os arquivos salvos. `jogo_entrada` com `menu: "ver"`
   mostra os botões e `acionar` aperta um. `jogo_print` mostra o quadro com HUD, `jogo_erros` os erros com arquivo e
   linha. `jogo_desempenho`: abra com `sem_vsync: true` e `janela: "1920x1080"`.
8. **Prove.** Grave em `testes/` uma partida que vence e uma que perde (`guia` `formatos 18`) e rode `partidas_jogar`.
   `verificar_pronto` faz a conferência inteira: compila, valida, joga e mede.
9. **Exporte.** `jogo_exportar` cria `<projeto>-exportado/`, ao lado do projeto.

Depois de cada passo, olhe a imagem antes de seguir. Um erro diz como corrigir; não repita a mesma chamada.

## Se falta uma ferramenta

A sua lista pode ser só um perfil. `guia` com `topico: "ferramentas"` mostra todas; `ferramentas <nome>`, os argumentos e um
exemplo; `ferramenta_usar` chama qualquer uma. Perfis: `essencial`, `cena`, `jogo`, `assets` e `tudo`, escolhidos na ligação
(`--perfil`).

## Convenções

- Metros, quilos, segundos, °C. Y para cima; a frente dos modelos é -Z; a origem dos personagens fica nos pés.
- Ids: minúsculas, sem acento nem `/`, únicos na cena. O jogador tem a etiqueta `jogador`. Projeto novo já traz um, com id `jogador`: mude o modelo dele ou remova antes de criar outro.
- Arquivos em RON: `cenas/`, `prefabs/`, `materiais/`, `ui/`, `assets/`, `audio/`, `scripts/`, `testes/`. Opcionais levam
  `Some(...)`; uma variante com estrutura leva parênteses duplos: `Modelo((caminho: "forma:caixa"))`.
- Em JSON (`cena_aplicar_ops`, `jogo_op`), a variante é `{"Modelo": {...}}` e o opcional vai direto, sem `Some`.
- Formas prontas: `forma:caixa`, `forma:esfera`, `forma:cilindro`, `forma:capsula`, `forma:plano`, `forma:cone`.
- Partículas custam: use onde o material é o assunto (água, lama, fogo, areia). O resto é `Modelo` (`modelo_colocar`); `modelo_importar`
  transforma a malha em partículas.
- `cena_aplicar_ops` e as outras de cena mudam a cena aberta; só `cena_salvar` grava. Quem escreve o arquivo da
  cena por `arquivo_escrever` precisa de `cena_carregar` depois.
- `desfazer` volta o seu último passo.
