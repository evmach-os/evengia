//! Catálogo das operações que a construção assistida pode usar — exatamente as do compositor
//! (`world::SceneOp`, com `SceneOp::Jogo` levando um `game::GameOp`) — com exemplos em JSON,
//! o esquema da resposta estruturada pedida ao motor-llm e a leitura/validação de cada item.

use game::GameOp;
use serde::{Deserialize, Serialize};
use world::SceneOp;

/// Operação do catálogo: nome, para que serve e um exemplo em JSON (o formato da `api`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OperacaoCatalogo {
    /// Variante de `SceneOp` (ou `Jogo/<variante de GameOp>`).
    pub nome: &'static str,
    /// Para que serve.
    pub descricao: &'static str,
    /// Exemplo em JSON.
    pub exemplo: &'static str,
}

/// As operações oferecidas pelo compositor (as únicas que um rascunho pode conter).
pub fn operacoes() -> Vec<OperacaoCatalogo> {
    vec![
        OperacaoCatalogo {
            nome: "ColocarPrefab",
            descricao: "coloca um prefab do projeto (casa, ponte, acampamento, mercado, encontro_inimigos...) com parâmetros",
            exemplo: r#"{"ColocarPrefab": {"id": "casa1", "caminho": "prefabs/casa.prefab.ron", "params": {"material": "pedra"}, "transform": {"translation": [-12.0, 0.0, 4.0]}}}"#,
        },
        OperacaoCatalogo {
            nome: "AdicionarEntidade",
            descricao: "acrescenta uma entidade: terreno (Gerador plano/mapa_alturas/terreno), água (Gerador agua), árvore/rocha (Gerador arvore/rocha), marcador de jogo (jogador, NPC, item), luz",
            exemplo: r#"{"AdicionarEntidade": {"entidade": {"id": "aldeao", "nome": "Aldeão perdido", "transform": {"translation": [12.0, 1.0, 3.0]}, "tags": ["npc"], "kind": {"Marcador": {"tipo": "personagem", "props": {"vida": 100.0}}}}}}"#,
        },
        OperacaoCatalogo {
            nome: "PintarMaterial",
            descricao: "pinta um material numa região do terreno e das partículas sólidas",
            exemplo: r#"{"PintarMaterial": {"id": "margens", "regiao": {"Caixa": {"min": [-4.5, -3.0, -25.0], "max": [4.5, 1.0, 25.0]}}, "material": "areia"}}"#,
        },
        OperacaoCatalogo {
            nome: "Fonte",
            descricao: "fonte de clima: Nuvem (chuva), Nascente, Vento, Ignicao (fogo), Temperatura",
            exemplo: r#"{"Fonte": {"id": "chuva", "fonte": {"Nuvem": {"umidade": 0.9, "altitude": 12.0, "area": [25.0, 25.0], "taxa": 8.0, "deriva": false}}}}"#,
        },
        OperacaoCatalogo {
            nome: "DefinirAmbiente",
            descricao: "hora inicial, estação, clima base e vento da cena",
            exemplo: r#"{"DefinirAmbiente": {"ambiente": {"hora_inicial": 21.5, "clima": "Temperado"}}}"#,
        },
        OperacaoCatalogo {
            nome: "Camera",
            descricao: "cria/atualiza/ativa câmeras",
            exemplo: r#"{"Camera": {"Adicionar": {"camera": {"id": "cam_jogador", "name": "Jogador", "mode": {"ThirdPerson": {"target": "jogador", "distance": 6.0, "height": 2.5, "min_distance": 1.0, "spring": 8.0, "yaw": 0.0, "pitch": -15.0}}, "fov_deg": 60.0, "near": 0.05, "far": 500.0}}}}"#,
        },
        OperacaoCatalogo {
            nome: "Transformar",
            descricao: "move, gira ou escala uma entidade existente",
            exemplo: r#"{"Transformar": {"id": "casa1", "transform": {"translation": [-10.0, 0.0, 2.0]}}}"#,
        },
        OperacaoCatalogo {
            nome: "DefinirPropriedade",
            descricao: "define uma propriedade por caminho (de uma entidade, ou da cena sem id: nome, descricao)",
            exemplo: r#"{"DefinirPropriedade": {"caminho": "nome", "valor": "Vila ribeirinha"}}"#,
        },
        OperacaoCatalogo {
            nome: "RemoverEntidade",
            descricao: "apaga uma entidade",
            exemplo: r#"{"RemoverEntidade": {"id": "pedra"}}"#,
        },
        OperacaoCatalogo {
            nome: "Jogo/DefinirJogador",
            descricao: "define a entidade do jogador",
            exemplo: r#"{"Jogo": {"DefinirJogador": {"id": "jogador"}}}"#,
        },
        OperacaoCatalogo {
            nome: "Jogo/Adicionar Gatilho",
            descricao: "cria um gatilho (volume Caixa/Esfera/Capsula) com efeitos ao entrar/permanecer",
            exemplo: r#"{"Jogo": {"Adicionar": {"elemento": {"Gatilho": {"id": "margem_leste", "volume": {"Caixa": {"centro": [14.0, 1.0, 0.0], "meia": [10.0, 3.0, 25.0]}}}}}}}"#,
        },
        OperacaoCatalogo {
            nome: "Jogo/Adicionar Objetivo",
            descricao: "define um objetivo (condição de conclusão na linguagem de condições, dependências)",
            exemplo: r#"{"Jogo": {"Adicionar": {"elemento": {"Objetivo": {"id": "atravessar", "titulo": "Atravesse o rio", "concluir": "inside('jogador', 'margem_leste')"}}}}}"#,
        },
        OperacaoCatalogo {
            nome: "Jogo/Adicionar Vitoria",
            descricao: "condição de vitória (lista de condições)",
            exemplo: r#"{"Jogo": {"Adicionar": {"elemento": {"Vitoria": {"id": "resgate", "titulo": "Aldeão salvo", "condicoes": ["objectives_done()"]}}}}}"#,
        },
        OperacaoCatalogo {
            nome: "Jogo/Adicionar Derrota",
            descricao: "condição de derrota (lista de condições)",
            exemplo: r#"{"Jogo": {"Adicionar": {"elemento": {"Derrota": {"id": "tempo", "titulo": "A noite caiu", "condicoes": ["time() > 150"]}}}}}"#,
        },
        OperacaoCatalogo {
            nome: "Jogo/Adicionar Interacao",
            descricao: "interação (Pegar, Falar, Usar, Abrir...) com uma entidade, com efeitos",
            exemplo: r#"{"Jogo": {"Adicionar": {"elemento": {"Interacao": {"id": "falar_aldeao", "tipo": "Falar", "rotulo": "Falar com o aldeão", "entidade": "aldeao", "alcance": 2.5, "efeitos": [{"ConcluirObjetivo": {"id": "resgatar"}}]}}}}}"#,
        },
        OperacaoCatalogo {
            nome: "Jogo/Adicionar Dialogo",
            descricao: "diálogo com nós e opções (efeitos por opção)",
            exemplo: r#"{"Jogo": {"Adicionar": {"elemento": {"Dialogo": {"id": "aldeao", "nos": [{"id": "oi", "falante": "aldeao", "texto": "Você veio me buscar?", "opcoes": [{"texto": "Siga-me.", "efeitos": [{"ConcluirObjetivo": {"id": "resgatar"}}]}]}]}}}}}"#,
        },
        OperacaoCatalogo {
            nome: "Jogo/Adicionar Spawn | Checkpoint | Item | Movimento | Regra",
            descricao: "nascimento do jogador, checkpoints, itens, movimento simples por ação 'andar', regras simples",
            exemplo: r#"{"Jogo": {"Adicionar": {"elemento": {"Movimento": {"entidade": "jogador", "velocidade": 4.0}}}}}"#,
        },
        OperacaoCatalogo {
            nome: "Jogo/DefinirRespawn | DefinirVariavel | DefinirInventario",
            descricao: "renascimento, variáveis iniciais e inventários iniciais",
            exemplo: r#"{"Jogo": {"DefinirRespawn": {"respawn": {"ativo": true, "atraso_s": 1.0, "vida": 100.0}}}}"#,
        },
    ]
}

/// Item da resposta do motor-llm.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ItemResposta {
    /// Descrição curta da mudança.
    pub descricao: String,
    /// Categoria (`terreno`, `água`, `construção`, `personagem`, `jogo`, `ambiente`, `câmera`).
    #[serde(default)]
    pub categoria: Option<String>,
    /// A operação, no JSON de `world::SceneOp`.
    pub op: serde_json::Value,
}

/// Resposta estruturada do motor-llm.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RespostaConstrucao {
    /// Resumo da fase proposta.
    #[serde(default)]
    pub resumo: Option<String>,
    /// Operações, em ordem de aplicação.
    pub operacoes: Vec<ItemResposta>,
}

/// Esquema JSON da resposta (o subconjunto que o cliente valida).
pub fn esquema_resposta() -> serde_json::Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "resumo": {"type": "string"},
            "operacoes": {
                "type": "array",
                "minItems": 1,
                "maxItems": 400,
                "items": {
                    "type": "object",
                    "properties": {
                        "descricao": {"type": "string", "minLength": 1},
                        "categoria": {"type": "string"},
                        "op": {"type": "object"}
                    },
                    "required": ["descricao", "op"]
                }
            }
        },
        "required": ["operacoes"]
    })
}

/// Lê uma operação do JSON, recusando o que não é operação do compositor. As de jogo
/// (`{"Jogo": ...}`) precisam ser um `game::GameOp` válido.
pub fn ler_operacao(v: &serde_json::Value) -> Result<SceneOp, String> {
    let op: SceneOp = serde_json::from_value(v.clone())
        .map_err(|e| format!("não é uma operação do compositor: {e}"))?;
    conferir_jogo(&op)?;
    Ok(op)
}

fn conferir_jogo(op: &SceneOp) -> Result<(), String> {
    match op {
        SceneOp::Jogo(j) => serde_json::from_value::<GameOp>(j.clone())
            .map(|_| ())
            .map_err(|e| format!("operação de jogo inválida: {e}")),
        SceneOp::Lote { ops, .. } => ops.iter().try_for_each(conferir_jogo),
        _ => Ok(()),
    }
}

/// Texto do catálogo para o prompt.
pub fn texto_catalogo() -> String {
    let mut s = String::new();
    for o in operacoes() {
        s.push_str(&format!("- {}: {}\n  {}\n", o.nome, o.descricao, o.exemplo));
    }
    s
}
