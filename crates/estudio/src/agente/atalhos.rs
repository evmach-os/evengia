//! Ações no nível em que as pessoas falam: "deixa menor", "põe um cachorro", "acaba em um minuto". Cada uma
//! vira as chamadas certas às ferramentas, com o lugar de uso incluído; o modelo só preenche o que a pessoa
//! disse. Tudo entra no mesmo desfazer do pedido.

use super::*;
use game::rules::GameRules;
use glam::Vec3;
use mcp::DescricaoFerramenta;
use std::path::Path;
use world::Scene;
use world::scene::{EntityKind, SceneEntity};

/// A cena aberta, para os ids e as posições.
pub(super) type Cena = Scene<GameRules>;

/// (nome, o que faz, campos). `ID` nos campos vira a lista dos objetos da cena.
fn lista() -> Vec<(&'static str, &'static str, Value)> {
    let id = json!("ID");
    let lado =
        json!({ "type": "string", "enum": ["direita", "esquerda", "frente", "atras", "cima"] });
    let nome = json!({ "type": "string", "minLength": 2, "maxLength": 40 });
    let ingles =
        json!({ "type": "string", "minLength": 4, "maxLength": 200, "description": "em inglês" });
    vec![
        (
            "mudar_tamanho",
            "Deixa um objeto maior ou menor. fator: 0.5 = metade, 2 = dobro",
            json!({ "id": id, "fator": { "type": "number", "minimum": 0.05, "maximum": 20 } }),
        ),
        (
            "mudar_cor",
            "Muda a cor de um objeto, do chão ou de uma luz (o sol também), ou clareia e escurece. cor: #RRGGBB",
            json!({ "id": id, "cor": { "type": "string", "minLength": 7, "maxLength": 7 } }),
        ),
        (
            "mudar_de_lugar",
            "Leva um objeto para perto de outro, do lado pedido (frente = lado da porta de uma casa)",
            json!({ "id": id, "perto_de": id, "lado": lado, "distancia_m": { "type": "number", "minimum": 0, "maximum": 50 } }),
        ),
        (
            "olhar_para",
            "Aponta a câmera para um objeto",
            json!({ "id": id, "de": { "type": "string", "enum": ["perto", "longe", "cima", "frente"] } }),
        ),
        (
            "por_objeto",
            "Põe um objeto, móvel, planta, bicho ou pessoa na cena: usa o que já existe ou cria o modelo 3D",
            json!({
                "nome": nome,
                "objeto_em_ingles": {
                    "type": "string", "minLength": 3, "maxLength": 80,
                    "description": "só a coisa, em inglês, com cor e material, sem lugar nem verbo: `a brown wooden chair`, `a young woman in a red dress`"
                },
                "altura_m": {
                    "type": "number", "minimum": 0.05, "maximum": 50,
                    "description": "altura de verdade, em metros"
                },
                "tamanho": { "type": "string", "enum": ["normal", "pequeno", "grande", "gigante"] },
                "comportamento": {
                    "type": "string", "enum": ["parado", "andando", "voando"],
                    "description": "voando = em volta de `perto_de`"
                },
                "perto_de": id, "lado": lado
            }),
        ),
        (
            "som_no_jogo",
            "Cria e já põe para tocar: música de fundo, som ambiente ou efeito no começo",
            json!({
                "tipo": { "type": "string", "enum": ["musica", "ambiente", "efeito"] },
                "descricao_em_ingles": ingles, "nome": nome,
                "quando": { "type": "string", "enum": ["sempre", "comeco", "chuva"] }
            }),
        ),
        (
            "limite_de_tempo",
            "O jogador perde quando o tempo acaba",
            json!({ "segundos": { "type": "integer", "minimum": 5, "maximum": 3600 } }),
        ),
        (
            "dar_vidas",
            "O jogador renasce e perde depois de morrer tantas vezes",
            json!({ "vidas": { "type": "integer", "minimum": 1, "maximum": 99 } }),
        ),
        (
            "juntar_para_ganhar",
            "Espalha coisas para o jogador juntar, conta na tela e ele ganha ao pegar todas",
            json!({
                "singular": nome, "plural": nome,
                "quantidade": { "type": "integer", "minimum": 1, "maximum": 12 }
            }),
        ),
        (
            "texto_na_tela",
            "Mostra um texto na tela durante o jogo",
            json!({
                "texto": { "type": "string", "minLength": 1, "maxLength": 80 },
                "onde": { "type": "string", "enum": ["alto", "meio", "baixo"] }
            }),
        ),
        (
            "exportar_o_jogo",
            "Gera o jogo pronto para mandar a outra pessoa",
            json!({ "nome": nome }),
        ),
    ]
}

/// Ferramentas comuns que um atalho cobre melhor: não aparecem junto com ele.
pub(super) const COBERTAS: &[&str] = &[
    "asset_musica",
    "asset_som",
    "asset_3d",
    "cena_aplicar_ops",
    "camera_definir",
    "camera_ativar",
    "corpo_gerar",
    "entidade_mover",
    "entidade_propriedade",
    "jogo_elemento",
    "jogo_exportar",
    "jogo_gatilho",
    "jogo_regra",
    "jogo_variavel",
    "material_criar",
    "material_pintar",
    "modelo_colocar",
    "projeto_empacotar",
    "ui_escrever",
    "visual_criar",
];

pub(super) fn e_atalho(nome: &str) -> bool {
    marcenaria::e_acao(nome) || lista().iter().any(|(n, ..)| *n == nome)
}

/// A primeira linha é o que foi feito; as outras, recados que a resposta repete à pessoa.
fn com_recado(feito: String, recado: Option<String>) -> String {
    recado.map_or(feito.clone(), |r| format!("{feito}\n{r}"))
}

/// Algo na cena já mata ou machuca o jogador.
fn tem_perigo(cena: &Cena) -> bool {
    let jogo = serde_json::to_string(&cena.game).unwrap_or_default();
    ["\"Matar\"", "\"Dano\"", "\"inimigos\":[{"]
        .iter()
        .any(|p| jogo.contains(p))
}

/// Uma vez já faz tudo o que o pedido quer: o número em "8 moedas" não pede para repetir a ação.
pub(super) fn de_uma_vez(nome: &str) -> bool {
    marcenaria::e_acao(nome)
        || [
            "limite_de_tempo",
            "dar_vidas",
            "juntar_para_ganhar",
            "exportar_o_jogo",
        ]
        .contains(&nome)
}

pub(super) fn descricoes(cena: &Cena) -> Vec<DescricaoFerramenta> {
    let ids: Vec<&str> = cena.entidades.iter().map(|e| e.id.as_str()).collect();
    if ids.is_empty() {
        return Vec::new();
    }
    lista()
        .into_iter()
        .map(|(nome, sobre, mut campos)| {
            let mut todos = Vec::new();
            if let Some(o) = campos.as_object_mut() {
                for (k, v) in o.iter_mut() {
                    if *v == "ID" {
                        *v = json!({ "type": "string", "enum": ids });
                    }
                    todos.push(k.clone());
                }
            }
            DescricaoFerramenta {
                nome: nome.into(),
                titulo: nome.replace('_', " "),
                descricao: format!("{sobre}."),
                esquema: json!({
                    "type": "object", "properties": campos, "required": todos,
                    "additionalProperties": false
                }),
                grupo: mcp::ToolGroup::Cena,
                somente_leitura: false,
            }
        })
        .collect()
}

/// `#RRGGBB` em 0 a 1.
pub(super) fn cor(hex: &str) -> Option<[f64; 3]> {
    let h = hex
        .strip_prefix('#')
        .filter(|h| h.len() == 6 && h.is_ascii())?;
    let c = |i: usize| {
        u8::from_str_radix(&h[i..i + 2], 16)
            .ok()
            .map(|v| f64::from(v) / 255.0)
    };
    Some([c(0)?, c(2)?, c(4)?])
}

/// Meia largura aproximada de um objeto, m: só para não pôr um dentro do outro.
pub(super) fn raio(e: &SceneEntity) -> f32 {
    let base = match &e.kind {
        EntityKind::Prefab { .. } => 4.0,
        _ => 0.6,
    };
    base * e.transform.scale.x.max(e.transform.scale.z).max(0.1)
}

pub(super) fn ao_lado(cena: &Cena, id: &str, lado: &str, distancia: f32) -> Vec3 {
    let Some(e) = cena.entidades.iter().find(|e| e.id == id) else {
        return Vec3::ZERO;
    };
    let p = e.transform.translation;
    let d = raio(e) + distancia;
    match lado {
        "esquerda" => p - d * Vec3::X,
        "frente" => p + d * Vec3::Z,
        "atras" => p - d * Vec3::Z,
        "cima" => p + d.max(3.0) * Vec3::Y,
        _ => p + d * Vec3::X,
    }
}

/// O elemento já está nas regras da cena (JSON de `GameRules`).
fn tem_elemento(jogo: &Value, tipo: &str, id: &str) -> bool {
    let lista = match tipo {
        "Gatilho" => &jogo["gatilhos"],
        "Objetivo" => &jogo["objetivos"],
        "Vitoria" => &jogo["vitoria"],
        "Derrota" => &jogo["derrota"],
        "Regra" => &jogo["regras"],
        "RegraMusica" => &jogo["musica"]["regras"],
        _ => return false,
    };
    lista
        .as_array()
        .is_some_and(|l| l.iter().any(|e| e["id"] == id))
}

/// Arquivo de estados com uma faixa só. O estado é um nome do formato, sem aspas: com elas o jogo recusa o
/// arquivo e toca a trilha padrão sem dizer nada na tela.
fn regras_de_musica(faixa: &str) -> String {
    format!(
        "// Música de fundo pedida pelo chat.\n(\n    version: 1,\n    faixas: {{ \"fundo\": (arquivo: \"{faixa}\", repetir: true, volume: 0.8) }},\n    estados: {{ exploracao: (faixa: \"fundo\", volume: 1.0) }},\n)\n"
    )
}

/// Nome de coisa que vai para a tela: só letras, espaço e hífen. Um modelo pequeno escreve "8 }8 moedas".
fn so_nome(t: &str) -> Option<String> {
    let limpo: String = t
        .chars()
        .map(|c| {
            if c.is_alphabetic() || c == '-' {
                c
            } else {
                ' '
            }
        })
        .collect();
    let limpo = limpo.split_whitespace().collect::<Vec<_>>().join(" ");
    (limpo.chars().count() > 1).then_some(limpo)
}

/// Nome de arquivo e de id: minúsculas sem acento.
pub(super) fn simples(nome: &str) -> String {
    let t: String = internas::sem_acento(nome)
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    t.trim_matches('_').to_string()
}

/// Tira o pedido e o lugar de uma descrição em inglês: "Add a bell on top of the house" vira "a bell". Com
/// o lugar junto, o gerador desenha a casa e não o sino.
pub(super) fn so_o_objeto(t: &str) -> String {
    let mut t = t.trim().trim_end_matches('.');
    for verbo in [
        "add ",
        "place ",
        "put ",
        "create ",
        "make ",
        "generate ",
        "draw ",
    ] {
        if t.get(..verbo.len())
            .is_some_and(|p| p.eq_ignore_ascii_case(verbo))
        {
            t = t[verbo.len()..].trim_start();
        }
    }
    // `to_ascii_lowercase` não muda o comprimento: os índices valem no original.
    let baixo = t.to_ascii_lowercase();
    let corte = [
        " next to ",
        " near ",
        " beside ",
        " behind ",
        " in front of ",
        " on top of ",
        " above ",
        " under ",
        " inside ",
        " around ",
        " at the ",
        " by the ",
        " to the ",
        " on the ",
        " in the ",
        " over the ",
        " standing",
        " placed",
        " located",
    ]
    .iter()
    .filter_map(|l| baixo.find(l))
    .filter(|i| *i > 2)
    .min()
    .unwrap_or(t.len());
    t[..corte].trim_end_matches([',', ' ', '.']).to_string()
}

/// Um modelo do projeto com esse nome.
pub(super) fn modelo_existente(projeto: &Path, nome: &str) -> Option<String> {
    let procura: Vec<String> = simples(nome)
        .split('_')
        .filter(|p| p.len() > 3)
        .map(str::to_string)
        .collect();
    crate::efeitos::Retrato::arquivos_de(projeto)
        .into_keys()
        .filter(|c| c.ends_with(".glb") && !c.contains("amostras/"))
        .find(|c| {
            let c = internas::sem_acento(c.rsplit('/').next().unwrap_or_default());
            procura.iter().any(|p| c.contains(p.as_str()))
        })
}

pub(super) fn texto<'a>(a: &'a Value, campo: &str) -> &'a str {
    a[campo].as_str().unwrap_or_default()
}

impl Agente {
    pub(super) async fn cena_aberta(&self) -> Option<Cena> {
        let args = json!({ "incluir_texto": true, "max_caracteres": 20_000_000 });
        let s = self.p.ferramentas.chamar("cena_ler", args, &|_| {}).await;
        // O RON vem depois do resumo e de uma linha em branco.
        let ron = s.texto.split_once("\n\n")?.1;
        Scene::from_ron_str(ron, "cena").ok()
    }

    /// Uma chamada de dentro do atalho, com cartão próprio. Tarefa longa é esperada.
    pub(super) async fn parte(
        &mut self,
        nome: &str,
        args: Value,
        cancelar: &Cancelamento,
    ) -> Result<Saida, Saida> {
        let r = self.parte_uma_vez(nome, args.clone(), cancelar).await;
        if self.sem_memoria.is_none() {
            return r;
        }
        // Faltou no meio: solta o modelo de conversa e tenta uma segunda vez.
        self.sem_memoria = None;
        crate::memoria::soltar_conversa(&self.p.motor).await;
        self.parte_uma_vez(nome, args, cancelar).await
    }

    async fn parte_uma_vez(
        &mut self,
        nome: &str,
        args: Value,
        cancelar: &Cancelamento,
    ) -> Result<Saida, Saida> {
        if let Err(e) = crate::memoria::abrir_espaco(&self.p.motor, nome).await {
            return Err(Saida::erro(e));
        }
        let c = ChamadaFerramenta {
            id: format!("atalho-{nome}"),
            nome: nome.into(),
            argumentos: args,
            recuperada: false,
            invalida: None,
        };
        let mut s = self.usar(c, cancelar).await.saida;
        if let Some(id) = s.dados["tarefa"].as_str().map(str::to_string) {
            s = match self.esperar_fim(&id, cancelar).await {
                Ok(s) => s,
                Err(_) => Saida::erro("cancelada"),
            };
        }
        if s.erro && crate::memoria::faltou(&s.texto) {
            s.texto = crate::memoria::explicar(nome, &s.texto);
            self.sem_memoria = Some(self.pedido.clone());
        }
        if s.erro { Err(s) } else { Ok(s) }
    }

    pub(super) async fn atalho(&mut self, nome: &str, a: &Value, cancelar: &Cancelamento) -> Saida {
        match self.fazer_atalho(nome, a, cancelar).await {
            Ok(t) => Saida::ok(t),
            Err(s) => s,
        }
    }

    async fn fazer_atalho(
        &mut self,
        nome: &str,
        a: &Value,
        x: &Cancelamento,
    ) -> Result<String, Saida> {
        if marcenaria::e_acao(nome) {
            return self.no_blender(nome, a, x).await;
        }
        let cena = self
            .cena_aberta()
            .await
            .ok_or_else(|| Saida::erro("não consegui ler a cena aberta"))?;
        let id = texto(a, "id").to_string();
        let achar = |id: &str| {
            cena.entidades
                .iter()
                .find(|e| e.id == id)
                .ok_or_else(|| Saida::erro(format!("não há `{id}` na cena")))
        };
        match nome {
            "mudar_tamanho" => {
                let e = achar(&id)?;
                let s = e.transform.scale * a["fator"].as_f64().unwrap_or(1.0) as f32;
                let args = json!({ "id": id, "escala": [s.x, s.y, s.z] });
                self.parte("entidade_mover", args, x).await?;
            }
            "mudar_cor" => {
                let c = cor(texto(a, "cor"))
                    .ok_or_else(|| Saida::erro("`cor` precisa ser como #A1B2C3"))?;
                self.pintar_objeto(achar(&id)?, c, x).await?;
            }
            "mudar_de_lugar" => {
                let e = achar(&id)?;
                let perto = texto(a, "perto_de");
                let folga = raio(e) + a["distancia_m"].as_f64().unwrap_or(1.0) as f32;
                let mut p = ao_lado(&cena, perto, texto(a, "lado"), folga);
                if texto(a, "lado") != "cima" {
                    p.y = e.transform.translation.y;
                }
                let args = json!({ "id": id, "posicao": [p.x, p.y, p.z] });
                self.parte("entidade_mover", args, x).await?;
            }
            "olhar_para" => {
                let e = achar(&id)?;
                let (p, r) = (e.transform.translation, raio(e));
                let de = p + match texto(a, "de") {
                    "perto" => Vec3::new(0.0, 1.5, 2.0 * r + 2.0),
                    "longe" => Vec3::new(0.0, 8.0, 4.0 * r + 14.0),
                    // Um pouco de lado: olhando reto para baixo a câmera não sabe qual é o alto.
                    "cima" => Vec3::new(0.0, 4.0 * r + 8.0, 0.5),
                    _ => Vec3::new(0.0, 2.0, 3.0 * r + 5.0),
                };
                let camera = cena.camera_ativa.clone().unwrap_or_else(|| "camera".into());
                let modo =
                    json!({ "FixedLookAt": { "position": [de.x, de.y, de.z], "target": id } });
                let args = json!({ "id": camera, "modo": modo, "ativar": true });
                self.parte("camera_definir", args, x).await?;
            }
            "por_objeto" => return self.por_objeto(&cena, a, x).await,
            "som_no_jogo" => return self.som_no_jogo(&cena, a, x).await,
            "limite_de_tempo" => {
                let s = a["segundos"].as_i64().unwrap_or(60);
                self.elemento(
                    "Derrota",
                    json!({
                        "id": "tempo_acabou", "titulo": "O tempo acabou",
                        "condicoes": [format!("time() > {s}")], "saida": { "tela": "derrota" }
                    }),
                    x,
                )
                .await?;
            }
            "dar_vidas" => {
                let mut recado = self.garantir_jogador(&cena, x).await?;
                let n = a["vidas"].as_i64().unwrap_or(3);
                if !cena.game.respawn.ativo {
                    // Sem renascer, a primeira morte já é a última.
                    let mut r = cena.game.respawn.clone();
                    r.ativo = true;
                    let op = json!({ "DefinirRespawn": { "respawn": r } });
                    self.parte("jogo_op", json!({ "op": op }), x).await?;
                }
                self.elemento(
                    "Derrota",
                    json!({
                        "id": "sem_vidas", "titulo": "Acabaram as vidas",
                        "condicoes": [format!("deaths() >= {n}")], "saida": { "tela": "derrota" }
                    }),
                    x,
                )
                .await?;
                if !tem_perigo(&cena) {
                    let falta = "ainda não há nada no jogo que tire vidas";
                    recado = Some(recado.map_or(falta.into(), |r| format!("{r}\n{falta}")));
                }
                return Ok(com_recado(format!("{n} vidas"), recado));
            }
            "juntar_para_ganhar" => return self.juntar(&cena, a, x).await,
            "texto_na_tela" => return self.texto_na_tela(a, x).await,
            "exportar_o_jogo" => {
                self.parte("cena_salvar", json!({}), x).await?;
                let args = json!({ "nome": texto(a, "nome") });
                return Ok(self.parte("jogo_exportar", args, x).await?.texto);
            }
            _ => return Err(Saida::erro(format!("não conheço `{nome}`"))),
        }
        Ok("feito".into())
    }

    async fn elemento(
        &mut self,
        tipo: &str,
        elemento: Value,
        x: &Cancelamento,
    ) -> Result<Saida, Saida> {
        // `substituir` exige que o elemento já exista; pedir de novo a mesma regra troca a de antes.
        let id = elemento["id"].as_str().unwrap_or_default().to_string();
        let existe = self
            .cena_aberta()
            .await
            .and_then(|c| serde_json::to_value(&c.game).ok())
            .is_some_and(|g| tem_elemento(&g, tipo, &id));
        let args = json!({ "tipo": tipo, "elemento": elemento, "substituir": existe });
        self.parte("jogo_elemento", args, x).await
    }

    /// Cor direto no objeto, ou por um material novo quando a aparência vem do material.
    async fn pintar_objeto(
        &mut self,
        e: &SceneEntity,
        [r, g, b]: [f64; 3],
        x: &Cancelamento,
    ) -> Result<(), Saida> {
        let kind = serde_json::to_value(&e.kind).unwrap_or_default();
        let dentro = kind
            .as_object()
            .and_then(|k| k.values().next())
            .cloned()
            .unwrap_or_default();
        let (caminho, valor) = match &e.kind {
            EntityKind::Modelo(_) => ("kind.cor".to_string(), json!([r, g, b, 1.0])),
            EntityKind::Luz(_) => ("kind.cor".to_string(), json!([r, g, b])),
            _ => {
                let (onde, atual) = if dentro["params"].is_object() {
                    ("kind.params.material", &dentro["params"]["material"])
                } else {
                    ("kind.material", &dentro["material"])
                };
                let Some(base) = atual.as_str() else {
                    return Err(Saida::erro(format!(
                        "não dá para mudar a cor de `{}`: ele não tem material",
                        e.id
                    )));
                };
                let nome = format!("{}_{}", simples(base), simples(&e.id));
                let args = json!({
                    "nome": nome, "base": base,
                    "mudancas": { "visual": { "color": [r, g, b] } }
                });
                self.parte("material_criar", args, x).await?;
                (onde.to_string(), json!(nome))
            }
        };
        let args = json!({ "id": e.id, "caminho": caminho, "valor": valor });
        self.parte("entidade_propriedade", args, x).await?;
        Ok(())
    }

    async fn som_no_jogo(
        &mut self,
        cena: &Cena,
        a: &Value,
        x: &Cancelamento,
    ) -> Result<String, Saida> {
        let chove = cena.entidades.iter().any(|e| {
            serde_json::to_value(&e.kind).is_ok_and(|k| {
                k["Fonte"]["Nuvem"]["taxa"]
                    .as_f64()
                    .is_some_and(|t| t > 0.0)
            })
        });
        if texto(a, "quando") == "chuva" && !chove {
            return Err(Saida::erro(
                "não há nuvem de chuva na cena; crie a chuva antes",
            ));
        }
        let (tipo, nome) = (texto(a, "tipo"), simples(texto(a, "nome")));
        let descricao = texto(a, "descricao_em_ingles");
        let (ferramenta, args) = if tipo == "musica" {
            (
                "asset_musica",
                json!({ "descricao": descricao, "duracao_s": 60, "laco": true, "nome": nome }),
            )
        } else {
            let duracao = if tipo == "ambiente" { 10 } else { 2 };
            (
                "asset_som",
                json!({ "descricao": descricao, "duracao_s": duracao, "nome": nome }),
            )
        };
        let s = self.parte(ferramenta, args, x).await?;
        let arquivo = s.dados["arquivo"].as_str().unwrap_or_default().to_string();
        if tipo != "efeito" || texto(a, "quando") == "sempre" {
            self.musica_de_fundo(&arquivo, x).await?;
            return Ok(format!("`{arquivo}` toca de fundo"));
        }
        // Trovão: com nuvem na cena, de tempos em tempos enquanto chove.
        let na_chuva = texto(a, "quando") == "chuva";
        let regra = if na_chuva {
            json!({
                "id": format!("som_{nome}"), "quando": "time() % 20 > 2 and time() % 20 < 4",
                // O padrão de uma regra é valer uma vez só; e a chuva cobre um som no volume comum.
                "uma_vez": false,
                "efeitos": [{ "TocarSom": { "som": arquivo, "volume": 4.0 } }]
            })
        } else {
            json!({
                "id": format!("som_{nome}"), "quando": "time() > 0.2", "uma_vez": true,
                "efeitos": [{ "TocarSom": { "som": arquivo } }]
            })
        };
        self.elemento("Regra", regra, x).await?;
        Ok(format!(
            "`{arquivo}` toca {}",
            if na_chuva {
                "de tempos em tempos, com a chuva"
            } else {
                "quando o jogo começa"
            }
        ))
    }

    /// A música do jogo sai de um arquivo de estados: o padrão (`exploracao`) passa a tocar esta.
    async fn musica_de_fundo(&mut self, arquivo: &str, x: &Cancelamento) -> Result<(), Saida> {
        let faixa = arquivo.trim_start_matches("audio/");
        let ron = regras_de_musica(faixa);
        let args = json!({ "caminho": "audio/fundo.music.ron", "conteudo": ron });
        self.parte("arquivo_escrever", args, x).await?;
        self.elemento(
            "RegraMusica",
            json!({ "id": "musica_de_fundo", "estado": "exploracao", "condicao": "true" }),
            x,
        )
        .await?;
        Ok(())
    }

    /// Coisas a juntar num círculo em volta do começo do jogador, contagem no painel e vitória.
    async fn juntar(&mut self, cena: &Cena, a: &Value, x: &Cancelamento) -> Result<String, Saida> {
        let recado = self.garantir_jogador(cena, x).await?;
        let n = a["quantidade"].as_u64().unwrap_or(5).clamp(1, 12);
        let um = so_nome(texto(a, "singular")).unwrap_or_else(|| "item".into());
        let varios = so_nome(texto(a, "plural")).unwrap_or_else(|| "itens".into());
        let base = simples(&um);
        let conta = format!("{base}_pegos");
        let inicio = cena
            .entidades
            .iter()
            .find(|e| {
                e.tags.iter().any(|t| t == "jogador")
                    || matches!(&e.kind, EntityKind::Marcador { tipo, .. } if tipo == "spawn")
            })
            .map_or(Vec3::ZERO, |e| e.transform.translation);
        let args = json!({ "nome": conta, "valor": 0, "inicial": true });
        self.parte("jogo_variavel", args, x).await?;
        // Pedir de novo troca as de antes.
        for e in &cena.entidades {
            if e.id
                .strip_prefix(&base)
                .is_some_and(|r| r.starts_with('_') && r[1..].parse::<u32>().is_ok())
            {
                self.parte("entidade_remover", json!({ "id": e.id }), x)
                    .await?;
            }
        }
        for i in 1..=n {
            let angulo = std::f32::consts::TAU * i as f32 / n as f32;
            let p = inicio + 6.0 * Vec3::new(angulo.cos(), 0.0, angulo.sin());
            let id = format!("{base}_{i}");
            let args = json!({
                "modelo": "esfera", "id": id, "nome": um, "tags": ["item", "objetivo"],
                "posicao": [p.x, p.y + 0.6, p.z], "tamanho": [0.6, 0.6, 0.12], "fisica": "nenhuma",
                "cor": [1.0, 0.8, 0.15, 1.0]
            });
            self.parte("modelo_colocar", args, x).await?;
            self.elemento(
                "Gatilho",
                json!({
                    "id": format!("pegar_{id}"), "nome": um,
                    "volume": { "Caixa": { "centro": [p.x, p.y + 1.0, p.z], "meia": [1.0, 1.5, 1.0] } },
                    "uma_vez": true,
                    "ao_entrar": [
                        { "SomarVar": { "nome": conta, "delta": 1.0 } },
                        { "TocarSom": { "som": "moeda" } },
                        { "Remover": { "entidade": id } }
                    ]
                }),
                x,
            )
            .await?;
        }
        let pronto = format!("var('{conta}') >= {n}");
        self.elemento(
            "Objetivo",
            json!({ "id": format!("juntar_{base}"), "titulo": format!("Junte {n} {varios}"), "concluir": pronto }),
            x,
        )
        .await?;
        self.elemento(
            "Vitoria",
            json!({
                "id": format!("juntou_{base}"), "titulo": format!("Você juntou {n} {varios}"),
                "condicoes": [pronto], "saida": { "tela": "vitoria" }
            }),
            x,
        )
        .await?;
        let t = format!("{varios}: ${{var.{conta}:.0}} de {n}");
        self.linha_no_painel(&format!("conta_{base}"), &t, "alto", x)
            .await?;
        Ok(com_recado(format!("{n} {varios} para juntar"), recado))
    }

    async fn texto_na_tela(&mut self, a: &Value, x: &Cancelamento) -> Result<String, Saida> {
        // O texto é da pessoa: `$` e aspas não podem virar código do painel.
        let t = texto(a, "texto")
            .replace(['"', '\\', '\n'], " ")
            .replace('$', "$$");
        let id = format!("texto_{}", simples(&t).chars().take(20).collect::<String>());
        self.linha_no_painel(&id, &t, texto(a, "onde"), x).await?;
        Ok("texto na tela".into())
    }

    /// Acrescenta uma linha ao painel do jogo, ou troca a de mesmo id.
    async fn linha_no_painel(
        &mut self,
        id: &str,
        t: &str,
        onde: &str,
        x: &Cancelamento,
    ) -> Result<(), Saida> {
        const PAINEL: &str = "ui/hud.ui.ron";
        let ancora = match onde {
            "meio" => "Centro",
            "baixo" => "Base",
            _ => "Topo",
        };
        let ron = std::fs::read_to_string(self.p.projeto.join(PAINEL))
            .map_err(|e| Saida::erro(format!("não li o painel do jogo: {e}")))?;
        let linha =
            format!("Texto((id: \"{id}\", ancora: {ancora}, texto: \"{t}\", estilo: \"numero\")),");
        let novo = por_linha(&ron, id, &linha)
            .ok_or_else(|| Saida::erro("o painel do jogo não tem onde pôr o texto"))?;
        let args = json!({ "caminho": PAINEL, "conteudo": novo });
        self.parte("ui_escrever", args, x).await?;
        Ok(())
    }
}

/// A linha entra no começo dos filhos do painel; a antiga de mesmo id sai.
fn por_linha(ron: &str, id: &str, linha: &str) -> Option<String> {
    let marca = format!("Texto((id: \"{id}\",");
    let sem: Vec<&str> = ron
        .lines()
        .filter(|l| !l.trim_start().starts_with(&marca))
        .collect();
    let ron = sem.join("\n");
    let i = ron.find("filhos: [")? + "filhos: [".len();
    Some(format!(
        "{}\n                    {linha}{}\n",
        &ron[..i],
        &ron[i..]
    ))
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn painel_ganha_e_troca_a_linha() {
        let ron = "(telas: [(raiz: Painel((filhos: [\n A,\n])))])";
        let a = por_linha(ron, "x", "Texto((id: \"x\", texto: \"um\")),").unwrap();
        assert!(a.contains("um") && a.contains(" A,"));
        let b = por_linha(&a, "x", "Texto((id: \"x\", texto: \"dois\")),").unwrap();
        assert!(b.contains("dois") && !b.contains("um"));
        assert!(por_linha("(telas: [])", "x", "").is_none());
    }

    #[test]
    fn cores_e_nomes() {
        assert_eq!(cor("#FF0000"), Some([1.0, 0.0, 0.0]));
        assert_eq!(cor("azul"), None);
        assert_eq!(simples("Bichinho de pelúcia!"), "bichinho_de_pelucia");
        assert!(e_atalho("mudar_cor") && !e_atalho("cena_ler"));
    }

    /// Lido pelo mesmo código do jogo.
    #[test]
    fn musica_no_formato_do_jogo() {
        let r =
            audio::MusicRules::de_ron(&regras_de_musica("calma.wav"), Path::new("fundo.music.ron"))
                .unwrap();
        assert_eq!(r.faixas["fundo"].arquivo, "calma.wav");
        assert_eq!(r.estados.len(), 1);
    }

    #[test]
    fn nome_na_tela_sem_lixo() {
        assert_eq!(so_nome("8 }8 moedas").as_deref(), Some("moedas"));
        assert_eq!(so_nome("maçã-verde").as_deref(), Some("maçã-verde"));
        assert_eq!(so_nome("moedas de ouro").as_deref(), Some("moedas de ouro"));
        assert_eq!(so_nome("8 }"), None);
    }

    #[test]
    fn so_substitui_o_que_existe() {
        let g = json!({ "derrota": [{ "id": "tempo_acabou" }], "musica": { "regras": [{ "id": "m" }] } });
        assert!(tem_elemento(&g, "Derrota", "tempo_acabou"));
        assert!(!tem_elemento(&g, "Derrota", "sem_vidas"));
        assert!(!tem_elemento(&g, "Vitoria", "x"));
        assert!(tem_elemento(&g, "RegraMusica", "m"));
    }

    /// Descrições que um modelo pequeno escreveu de verdade.
    #[test]
    fn descricao_fica_so_com_o_objeto() {
        for (veio, fica) in [
            ("Add a bell on top of the house", "a bell"),
            ("Add a person standing next to the house.", "a person"),
            ("Add flowers near the door", "flowers"),
            ("Add a bird flying around the house", "a bird flying"),
            ("Place a cow grazing on the ground", "a cow grazing"),
            (
                "Place a wooden chair in front of the door.",
                "a wooden chair",
            ),
            (
                "Add a giant dinosaur dog to the scene.",
                "a giant dinosaur dog",
            ),
            (
                "a young woman in a red dress",
                "a young woman in a red dress",
            ),
        ] {
            assert_eq!(so_o_objeto(veio), fica);
        }
    }

    /// Os formatos que os atalhos escrevem existem no jogo.
    #[test]
    fn elementos_no_formato_do_jogo() {
        for (tipo, e) in [
            (
                "d",
                json!({ "id": "a", "titulo": "t", "condicoes": ["time() > 5"], "saida": { "tela": "derrota" } }),
            ),
            (
                "d",
                json!({ "id": "a", "titulo": "t", "condicoes": ["deaths() >= 3"], "saida": { "tela": "derrota" } }),
            ),
        ] {
            assert_eq!(tipo, "d");
            serde_json::from_value::<game::rules::Final>(e).unwrap();
        }
        serde_json::from_value::<game::rules::Gatilho>(json!({
            "id": "g", "volume": { "Caixa": { "centro": [0.0, 1.0, 0.0], "meia": [1.0, 1.0, 1.0] } },
            "uma_vez": true,
            "ao_entrar": [
                { "SomarVar": { "nome": "x", "delta": 1.0 } }, { "TocarSom": { "som": "moeda" } },
                { "Remover": { "entidade": "m" } }
            ]
        }))
        .unwrap();
    }
}
