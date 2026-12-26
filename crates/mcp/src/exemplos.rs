//! Um exemplo de argumentos por ferramenta. Vai em `guia`, na mensagem de argumento inválido e, nas que
//! recebem um objeto livre, no `inputSchema` (`examples`): quem errou vê uma chamada que funciona. Um teste confere cada um contra o
//! esquema, e as operações contra os tipos da engine.

use serde_json::{Value, json};

/// As que recebem um objeto livre: sem exemplo no esquema, a primeira chamada seria um palpite. As demais
/// mostram o exemplo em `guia` e no erro, para não pesar na lista.
const NO_ESQUEMA: &[&str] = &[
    "cena_aplicar_ops",
    "jogo_elemento",
    "jogo_regra",
    "jogo_op",
    "jogo_roteiro",
    "som_sintetizar",
    "blender_executar",
];

/// Esquema como vai na lista do cliente.
pub fn esquema(t: &crate::ToolDef) -> Value {
    let mut e = t.input_schema.clone();
    if NO_ESQUEMA.contains(&t.nome.as_str())
        && let Some(x) = exemplo(&t.nome)
    {
        e["examples"] = json!([x]);
    }
    e
}

/// Exemplo de argumentos da ferramenta (`None` = sem argumentos ou óbvia pelo esquema).
pub fn exemplo(ferramenta: &str) -> Option<Value> {
    Some(match ferramenta {
        "guia" => json!({ "topico": "formatos 4.9" }),
        "jogo_pronto" => json!({
            "tipo": "inimigo", "id": "bandido_1", "posicao": [0, 0, -8], "patrulha": [[0, 0, -8], [5, 0, -8]],
            "saque": [{ "item": "moeda", "quantidade": 5 }]
        }),
        "kit_listar" => json!({ "categoria": "personagens" }),
        "ferramenta_usar" => {
            json!({ "nome": "luz_criar", "argumentos": { "tipo": "Ponto", "posicao": [0, 2, 0] } })
        }
        "arquivo_ler" => json!({ "caminho": "cenas/fase1.scene.ron" }),
        "arquivo_escrever" => json!({
            "caminho": "scripts/Contador.cs",
            "conteudo": "using Evengia.Sdk;\n\n[Script(\"contador\")]\npublic sealed class Contador : GameScript\n{\n    public override void OnTick(ScriptContext ctx, float dt)\n    {\n        if (ctx.Input.KeyPressed(\"h\")) ctx.Vars.Set(\"pontos\", ctx.Vars.Get(\"pontos\", 0L) + 1);\n    }\n}\n"
        }),
        "arquivo_editar" => {
            json!({ "caminho": "scripts/Contador.cs", "antigo": "+ 1", "novo": "+ 5" })
        }
        "print" => json!({ "camera": "editor", "largura": 1280, "altura": 720 }),
        "print_sequencia" => json!({ "quadros": 4, "passos_entre": 30 }),
        "sdf_criar" => json!({
            "forma": { "Caixa": { "meias": [1.0, 0.5, 1.0] } }, "material": "pedra",
            "posicao": [0, 0.5, 0], "id": "bloco"
        }),
        "terreno_gerar" => {
            json!({ "id": "terreno", "tamanho": [128, 128], "escala_altura": 6, "seed": 7 })
        }
        "arvore_gerar" => {
            json!({ "id": "arvore_1", "posicao": [4, 0, -3], "especie": "Pinheiro", "idade_anos": 20 })
        }
        "rocha_gerar" => {
            json!({ "id": "rocha_1", "posicao": [2, 0, 1], "rugosidade": 0.4, "seed": 3 })
        }
        "gerador_criar" => json!({
            "id": "piso", "tipo": "plano", "params": { "material": "terra" }
        }),
        "modelo_importar" => {
            json!({ "caminho": "assets/bau.glb", "id": "bau_1", "posicao": [3, 0, 0] })
        }
        "modelo_colocar" => json!({
            "modelo": "kit:aventureiro", "id": "jogador", "tags": ["jogador"], "posicao": [0, 0, 5],
            "personagem": { "altura": 1.8, "velocidade": 4 },
            "animacao": { "inicial": "parado" }
        }),
        "sprite_colocar" => json!({
            "imagem": "assets/moeda.png", "id": "moeda_1", "posicao": [2, 1, 0], "tamanho": [0.5, 0.5],
            "folha": [6, 1], "animacoes": { "girar": [0, 6, 10] }, "inicial": "girar"
        }),
        "emissor_criar" => json!({
            "id": "fumaca", "posicao": [0, 1, 0], "taxa": 15, "vida": [1.5, 3], "velocidade": [0.3, 0.8],
            "tamanho": [0.2, 0.9], "cor_inicio": [0.5, 0.5, 0.5, 0.6], "cor_fim": [0.5, 0.5, 0.5, 0]
        }),
        "cena_aplicar_ops" => json!({ "ops": [
            { "AdicionarEntidade": { "entidade": {
                "id": "caixote", "nome": "Caixote",
                "transform": { "translation": [2.0, 0.5, 0.0] },
                "kind": { "Modelo": {
                    "caminho": "forma:caixa", "material": "madeira",
                    "fisica": { "tipo": "Dinamico" }
                } }
            } } },
            { "Transformar": { "id": "caixote", "transform": { "translation": [3.0, 0.5, 0.0] } } }
        ] }),
        "prefab_colocar" => {
            json!({ "caminho": "prefabs/casa.prefab.ron", "id": "casa_1", "posicao": [10, 0, 4] })
        }
        "prefab_criar" => json!({ "nome": "Poste", "entidades": ["poste_base", "poste_luz"] }),
        "superficie_em" => json!({ "x": 2, "z": -4, "ignorar": ["caixote"] }),
        "entidade_mover" => json!({ "id": "caixote", "posicao": [3, 0.5, 0] }),
        "entidade_propriedade" => {
            json!({ "id": "caixote", "caminho": "transform.translation.y", "valor": 1.5 })
        }
        "entidade_renomear" => json!({ "id": "caixote", "nome": "Caixote velho" }),
        "material_pintar" => json!({
            "material": "lama",
            "regiao": { "caixa": { "min": [-2, -1, -2], "max": [2, 1, 2] } }
        }),
        "ambiente_definir" => {
            json!({ "hora_inicial": 17.5, "clima": "Temperado", "umidade_base": 0.6 })
        }
        "fonte_criar" => {
            json!({ "tipo": "nuvem", "id": "chuva", "posicao": [0, 20, 0], "umidade": 0.9, "area": [20, 20] })
        }
        "luz_criar" => {
            json!({ "id": "tocha", "tipo": "Ponto", "posicao": [0, 2, 0], "cor": [1.0, 0.7, 0.4], "intensidade": 20, "alcance": 8 })
        }
        "camera_definir" => json!({
            "id": "cam_jogador", "ativar": true,
            "modo": { "ThirdPerson": {
                "target": "jogador", "distance": 4, "height": 1.6, "min_distance": 1, "spring": 8, "yaw": 0, "pitch": -10
            } }
        }),
        "camera_ativar" => json!({ "id": "cam_jogador", "transicao_s": 0.5 }),
        "marcador_criar" => json!({ "tipo": "inicio", "id": "nascimento", "posicao": [0, 0, 5] }),
        "cena_nova" => {
            json!({ "caminho": "cenas/fase1.scene.ron", "nome": "Fase 1", "dim": "3d", "chao": true })
        }
        "cena_carregar" => json!({ "caminho": "cenas/fase1.scene.ron" }),
        "material_criar" => {
            json!({ "nome": "tijolo", "base": "pedra", "mudancas": { "physics": { "density": 1900 } } })
        }
        "visual_criar" => {
            json!({ "nome": "metal_azul", "cor_base": [0.1, 0.2, 0.6, 1.0], "metalico": 1.0, "rugosidade": 0.3 })
        }
        "asset_importar" => json!({ "origem": "entrada/bau.glb", "nome": "bau", "licenca": "CC0" }),
        "projeto_criar" => json!({ "modelo": "acao-terceira-pessoa", "nome": "O Farol" }),
        "jogo_op" => json!({ "op": { "DefinirVariavel": { "nome": "ouro", "valor": 10 } } }),
        "jogo_gatilho" => {
            json!({ "id": "porta", "centro": [0, 1, -8], "meias": [1, 1, 0.5], "etiqueta": "jogador" })
        }
        "jogo_regra" => json!({
            "id": "abre_porta", "quando": "var(\"chaves\") >= 1",
            "entao": [{ "DefinirVar": { "nome": "porta_aberta", "valor": true } }]
        }),
        "jogo_elemento" => json!({
            "tipo": "Objetivo",
            "elemento": { "id": "achar_chave", "titulo": "Ache a chave", "concluir": "var(\"chaves\") >= 1" }
        }),
        "jogo_variavel" => json!({ "nome": "chaves", "valor": 0, "inicial": true }),
        "jogo_evento" => json!({ "tipo": "porta.aberta", "origem": "porta" }),
        "som_sintetizar" => json!({
            "nome": "vila",
            "partitura": {
                "bpm": 96, "emenda": true,
                "instrumentos": {
                    "alaude": { "camadas": [{ "onda": "Corda" }], "sustentacao": 1, "soltura": 0.4 },
                    "baixo": {
                        "camadas": [{ "onda": "Triangulo" }], "decaimento": 0.6, "sustentacao": 0.4,
                        "filtro": { "tipo": "PassaBaixa", "corte": 600 }
                    },
                    "chocalho": {
                        "camadas": [{ "onda": "Ruido" }], "decaimento": 0.06, "sustentacao": 0, "soltura": 0.02,
                        "filtro": { "tipo": "PassaAlta", "corte": 6000 }
                    }
                },
                "faixas": [
                    { "instrumento": "alaude", "notas": "A4:0.5 C5 E5 C5 | G4 B4 D5 B4 | F4 A4 C5 A4 | E4 G#4 B4 E5", "pan": -0.2 },
                    { "instrumento": "baixo", "notas": "A2:2 G2 F2 E2", "ganho": 0.8 },
                    { "instrumento": "chocalho", "notas": "(-:0.5 x)x8", "ganho": 0.3, "pan": 0.4 }
                ],
                "reverberacao": { "tamanho": 0.4, "mistura": 0.2 }
            }
        }),
        "som_conferir" => json!({ "caminho": "audio/vila.wav" }),
        "jogo_elemento_remover" => json!({ "tipo": "Objetivo", "id": "achar_chave" }),
        "ui_escrever" => json!({
            "caminho": "ui/aviso.ui.ron",
            "conteudo": "(version: 1, telas: [(id: \"aviso\", tipo: Modal, raiz: Coluna((filhos: [Texto((texto: \"Cuidado!\")), Botao((id: \"ok\", texto: \"Certo\", acao: Voltar))])))])"
        }),
        "personagem_acao" => {
            json!({ "entidade": "jogador", "acao": "andar", "eixo": [0, 1], "passos_depois": 60 })
        }
        "musculos_definir" => json!({ "id": "criatura", "ativacoes": [0.2, 0.8] }),
        "asset_aperfeicoar" => {
            json!({ "arquivo": "assets/bau.glb", "instrucao": "madeira mais escura" })
        }
        "asset_imagem" => {
            json!({ "descricao": "ícone de poção vermelha, estilo pintado", "largura": 512, "altura": 512, "transparente": true, "nome": "icone_pocao" })
        }
        "asset_voz" => {
            json!({ "texto": "Traga o medalhão de volta.", "idioma": "pt-BR", "nome": "fala_ancia_1" })
        }
        "asset_musica" => {
            json!({ "descricao": "calm medieval village, lute and flute", "duracao_s": 60, "nome": "vila" })
        }
        "asset_som" => {
            json!({ "descricao": "sword hitting a wooden shield", "duracao_s": 1, "nome": "golpe" })
        }
        "blender_estado" => json!({ "operacoes": true, "filtro": "malha" }),
        "blender_executar" => json!({
            "operacao": "render.imagem",
            "argumentos": { "arquivo": "assets/icone_espada.png", "objetos": ["espada"], "giro": 35, "inclinacao": 20, "largura": 256, "altura": 256 }
        }),
        "tarefa_estado" => json!({ "tarefa": "t1", "esperar_s": 30 }),
        "jogo_abrir" => json!({ "cena": "cenas/fase1.scene.ron", "janela": "1280x720" }),
        "jogo_entrada" => json!({ "passos": [
            { "teclas": ["w", "shift_esq"], "quadros": 60 },
            { "teclas": ["espaco"], "quadros": 3, "pausa": 20 },
            { "mouse": [12, 0], "quadros": 20 }
        ] }),
        "jogo_print" => json!({ "recorte": [0, 0, 0.4, 0.3] }),
        "jogo_erros" => json!({ "log": "warn", "limite": 50 }),
        "jogo_roteiro" => json!({
            "passos": [
                { "menu": { "acionar": "Novo jogo" } },
                { "esperar": { "condicao": "time() > 1", "limite_s": 20 } },
                { "entrada": { "teclas": ["w"], "quadros": 120 } },
                { "print": "depois_de_andar" },
                { "conferir": { "condicao": "alive(\"jogador\")" } }
            ],
            "limite_s": 120
        }),
        "jogo_exportar" => {
            json!({ "nome": "O Farol", "versao": "1.0.0", "icone": "assets/icone.png" })
        }
        "jogo_avaliar" => json!({ "expressao": "var(\"chaves\") >= 1" }),
        "fase_rodar_headless" => json!({
            "segundos": 10,
            "acoes": [{ "segundo": 1, "entidade": "jogador", "acao": "andar", "eixo": [0, 1] }]
        }),
        "projeto_validar" => json!({ "scripts": true }),
        _ => return None,
    })
}

#[cfg(test)]
mod testes {
    use super::*;

    #[tokio::test]
    async fn exemplos_obedecem_ao_esquema() {
        let pasta = std::env::temp_dir().join(format!("evengia-exemplos-{}", std::process::id()));
        std::fs::create_dir_all(&pasta).unwrap();
        let servidor = crate::launcher::servidor_de_espera(pasta.clone(), Vec::new)()
            .await
            .unwrap();
        let todas = servidor.definicoes();
        let mut erros = Vec::new();
        for t in &todas {
            let obrigatorios = t.input_schema["required"].as_array().map_or(0, Vec::len);
            match exemplo(&t.nome) {
                Some(e) => {
                    for x in crate::schema::validar(&t.input_schema, &e) {
                        erros.push(format!("{}: {x}", t.nome));
                    }
                }
                None if obrigatorios > 1 => {
                    erros.push(format!("{}: pede vários campos e não tem exemplo", t.nome));
                }
                None => {}
            }
            // os clientes cortam descrições longas
            let n = t.descricao.len();
            if n > 2000 {
                erros.push(format!("{}: descrição com {n} bytes", t.nome));
            }
        }
        std::fs::remove_dir_all(&pasta).ok();
        assert!(erros.is_empty(), "{}", erros.join("\n"));
    }

    #[test]
    fn operacoes_dos_exemplos_existem_na_engine() {
        let ops = exemplo("cena_aplicar_ops").unwrap()["ops"].clone();
        serde_json::from_value::<Vec<world::SceneOp>>(ops).unwrap();
        let op = exemplo("jogo_op").unwrap()["op"].clone();
        serde_json::from_value::<game::GameOp>(op).unwrap();
        let tela = exemplo("ui_escrever").unwrap();
        let d = ui::validate::validar_texto(tela["conteudo"].as_str().unwrap(), "aviso.ui.ron");
        assert!(d.is_empty(), "{d:?}");
        let entao = exemplo("jogo_regra").unwrap()["entao"].clone();
        serde_json::from_value::<Vec<game::Effect>>(entao).unwrap();
    }
}
