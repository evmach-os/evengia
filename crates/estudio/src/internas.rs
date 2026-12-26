//! Ferramentas do próprio agente (plano, verificação, pergunta, busca) e quais do catálogo vão ao
//! modelo.
//!
//! Vai um conjunto por vez, conforme a parte do trabalho; o modelo troca de conjunto com `trocar_ferramentas` e chama
//! qualquer outra por `ferramenta_usar`.

use crate::contexto::tokens;
use crate::plano::{EstadoEtapa, Etapa, Plano};
use mcp::DescricaoFerramenta;
use motor::Ferramenta;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const PLANO_DEFINIR: &str = "plano_definir";
pub(crate) const PLANO_MARCAR: &str = "plano_marcar";
pub(crate) const VERIFICAR: &str = "verificar_pronto";
pub(crate) const PERGUNTAR: &str = "perguntar_usuario";
pub(crate) const GUIA: &str = "trocar_ferramentas";
pub(crate) const CHAMAR: &str = "ferramenta_usar";
pub(crate) const ROBO: &str = "jogo_robo";

/// Um conjunto por etapa do trabalho: poucas ferramentas de cada vez. O catálogo inteiro custa mais de
/// 20 mil tokens por volta e confunde os modelos pequenos.
struct Conjunto {
    nome: &'static str,
    /// Para que serve, no `trocar_ferramentas`.
    sobre: &'static str,
    /// Começos de palavra do pedido que escolhem este conjunto.
    pistas: &'static [&'static str],
    ferramentas: &'static [&'static str],
}

/// Na ordem de escolha: o primeiro com mais pistas no pedido vence.
const CONJUNTOS: &[Conjunto] = &[
    Conjunto {
        nome: "projeto",
        sobre: "começar um jogo, escolher modelo de jogo, ver o que há no projeto",
        pistas: &["projeto", "comec", "novo jogo", "genero", "template"],
        ferramentas: &[
            "projeto_info",
            "modelos_de_jogo",
            "projeto_criar",
            "projeto_validar",
            "arquivo_listar",
            "arquivo_ler",
            "cena_carregar",
            "licencas_listar",
        ],
    },
    Conjunto {
        nome: "cena",
        sobre: "pôr, mover, pintar e tirar objetos; materiais; salvar a cena",
        pistas: &[
            "cena", "coloc", "objeto", "caixa", "mov", "material", "pint", "cor ", "remov", "tir",
        ],
        ferramentas: &[
            "modelo_colocar",
            "entidades_listar",
            "entidade_inspecionar",
            "entidade_mover",
            "entidade_propriedade",
            "entidade_remover",
            "material_criar",
            "visual_criar",
            "luz_criar",
            "cena_salvar",
            "print_sequencia",
        ],
    },
    Conjunto {
        nome: "mundo",
        sobre: "terreno, plantas, rochas, água, clima, câmeras e luz do dia",
        pistas: &[
            "mundo", "terreno", "arvor", "rocha", "agua", "chuva", "clima", "camera", "floresta",
        ],
        ferramentas: &[
            "terreno_gerar",
            "arvore_gerar",
            "rocha_gerar",
            "gerador_criar",
            "fonte_criar",
            "ambiente_definir",
            "camera_definir",
            "camera_ativar",
            "mundo_gerar",
            "cena_salvar",
        ],
    },
    Conjunto {
        nome: "assets",
        sobre: "gerar imagem, modelo 3D, música, som e voz; importar arquivos",
        pistas: &[
            "asset", "imagem", "3d", "musica", "som", "voz", "textura", "import", "gera",
        ],
        ferramentas: &[
            "asset_imagem",
            "asset_3d",
            "asset_aperfeicoar",
            "asset_musica",
            "asset_som",
            "asset_voz",
            "asset_importar",
            "som_sintetizar",
            "tarefa_estado",
            "tarefa_cancelar",
            "modelo_colocar",
        ],
    },
    Conjunto {
        nome: "regras",
        sobre: "objetivos, vitória, derrota, gatilhos, variáveis, itens, telas e partidas de teste",
        pistas: &[
            "regra", "objetivo", "vitoria", "derrota", "gatilho", "vida", "ponto", "tela", "hud",
            "menu",
        ],
        ferramentas: &[
            "jogo_elemento",
            "jogo_elemento_remover",
            "jogo_regra",
            "jogo_gatilho",
            "jogo_variavel",
            "jogo_analisar",
            "ui_escrever",
            "partidas_jogar",
            "arquivo_ler",
            "arquivo_editar",
            "cena_salvar",
            "guia",
        ],
    },
    Conjunto {
        nome: "codigo",
        sobre: "ler e escrever arquivos e scripts C#",
        pistas: &["script", "codigo", "c#", "arquivo", "program"],
        ferramentas: &[
            "arquivo_listar",
            "arquivo_ler",
            "arquivo_escrever",
            "arquivo_editar",
            "arquivo_remover",
            "scripts_validar",
            "scripts_formatar",
            "projeto_validar",
            "guia",
        ],
    },
    Conjunto {
        nome: "jogar",
        sobre: "abrir o jogo, jogar, ver a tela, medir, verificar e exportar",
        pistas: &[
            "jog",
            "test",
            "print",
            "fps",
            "desempenho",
            "export",
            "verific",
            "erro",
        ],
        ferramentas: &[
            "jogo_abrir",
            "jogo_entrada",
            "jogo_print",
            "jogo_erros",
            "jogo_desempenho",
            "jogo_roteiro",
            "jogo_fechar",
            "partidas_jogar",
            "jogo_exportar",
            "tarefa_estado",
        ],
    },
    Conjunto {
        nome: "blender",
        sobre: "modelar no Blender e trazer para o jogo",
        pistas: &["blender"],
        ferramentas: &[
            "blender_estado",
            "blender_abrir",
            "blender_executar",
            "asset_importar",
            "modelo_colocar",
            "cena_salvar",
        ],
    },
];

/// Nomes dos conjuntos.
fn nomes() -> Vec<&'static str> {
    CONJUNTOS.iter().map(|c| c.nome).collect()
}

/// O conjunto para começar um pedido.
pub(crate) fn conjunto_do_pedido(pedido: &str, missao: bool) -> &'static str {
    if missao {
        return "projeto";
    }
    let t = sem_acento(pedido);
    let pontos = |c: &Conjunto| c.pistas.iter().filter(|p| t.contains(**p)).count();
    // `max_by_key` fica com o último empate; invertido, com o primeiro.
    CONJUNTOS
        .iter()
        .rev()
        .max_by_key(|c| pontos(c))
        .filter(|c| pontos(c) > 0)
        .map_or("cena", |c| c.nome)
}

fn f(nome: &str, descricao: &str, esquema: Value) -> Ferramenta {
    Ferramenta {
        nome: nome.into(),
        descricao: descricao.into(),
        esquema,
    }
}

fn objeto(propriedades: Value, obrigatorios: &[&str]) -> Value {
    json!({
        "type": "object", "properties": propriedades,
        "required": obrigatorios, "additionalProperties": false
    })
}

pub(crate) fn proprias() -> Vec<Ferramenta> {
    let etapa = objeto(
        json!({ "id": { "type": "string" }, "titulo": { "type": "string" } }),
        &["id", "titulo"],
    );
    vec![
        f(
            PLANO_DEFINIR,
            "Mostra ao usuário o plano de trabalho. Chamar de novo troca o plano; etapas de mesmo id mantêm a situação.",
            objeto(
                json!({ "etapas": { "type": "array", "minItems": 1, "maxItems": 40, "items": etapa } }),
                &["etapas"],
            ),
        ),
        f(
            PLANO_MARCAR,
            "Muda a situação de uma etapa do plano. Só marque `feita` o que você verificou.",
            objeto(
                json!({
                    "id": { "type": "string" },
                    "estado": { "type": "string", "enum": ["pendente", "fazendo", "feita", "descartada"] },
                    "nota": { "type": "string" }
                }),
                &["id", "estado"],
            ),
        ),
        f(
            VERIFICAR,
            "Mede se o jogo está pronto: compila, arquivos válidos, todas as partidas de `testes/` no fim esperado (uma vence, uma perde), roteiro curto no jogo de verdade sem erro e tempo de quadro. Leva alguns minutos.",
            objeto(json!({}), &[]),
        ),
        f(
            ROBO,
            "Um robô joga com entradas ao acaso, procurando erros de C#, quedas, congelamentos e menus sem saída.",
            objeto(
                json!({
                    "partidas": { "type": "integer", "minimum": 1, "maximum": 10 },
                    "rodadas": { "type": "integer", "minimum": 5, "maximum": 300, "description": "Cerca de um segundo cada (padrão: 60)." },
                    "semente": { "type": "integer", "minimum": 0 }
                }),
                &[],
            ),
        ),
        f(
            PERGUNTAR,
            "Pergunta algo que só o usuário decide e que muda o trabalho. Não use para pedir permissão nem para o que dá para descobrir.",
            objeto(
                json!({
                    "pergunta": { "type": "string" },
                    "opcoes": { "type": "array", "items": { "type": "string" }, "maxItems": 5 }
                }),
                &["pergunta"],
            ),
        ),
    ]
}

/// Descrição curta: as primeiras frases, até perto de 200 letras.
fn curta(t: &str) -> String {
    let mut fim = 0;
    for (i, _) in t.match_indices(". ") {
        if i > 200 {
            break;
        }
        fim = i + 1;
    }
    if t.chars().count() <= 200 || fim == 0 {
        t.chars().take(240).collect()
    } else {
        t[..fim].to_string()
    }
}

fn de_catalogo(d: &DescricaoFerramenta) -> Ferramenta {
    f(&d.nome, &curta(&d.descricao), d.esquema.clone())
}

/// Tokens que as definições ocupam em cada volta.
pub(crate) fn tamanho(fs: &[Ferramenta]) -> u32 {
    tokens(
        fs.iter()
            .map(|f| f.nome.len() + f.descricao.len() + f.esquema.to_string().len())
            .sum(),
    )
}

/// Ferramentas fora do conjunto que entram por se parecerem com o pedido.
const PARECIDAS: usize = 4;

/// Começos das palavras de um texto, sem acento. O que está entre crases é nome dado pelo usuário.
pub(crate) fn raizes(t: &str) -> BTreeSet<String> {
    let t: String = t.split('`').step_by(2).collect::<Vec<_>>().join(" ");
    sem_acento(&t)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|p| p.chars().count() > 2)
        .map(|p| p.chars().take(4).collect())
        .collect()
}

/// Nomes das mais parecidas com o pedido.
pub(crate) fn parecidas_com(catalogo: &[DescricaoFerramenta], pedido: &str) -> Vec<String> {
    parecidas(catalogo, pedido, &[])
        .into_iter()
        .map(|d| d.nome.clone())
        .collect()
}

/// As ferramentas mais parecidas com o pedido, sem as de `fora`. Palavra rara no catálogo pesa mais, e no
/// nome ou no título pesa o triplo.
fn parecidas<'a>(
    catalogo: &'a [DescricaoFerramenta],
    pedido: &str,
    fora: &[&str],
) -> Vec<&'a DescricaoFerramenta> {
    let fichas: Vec<_> = catalogo
        .iter()
        .map(|d| {
            let nome = raizes(&format!("{} {}", d.nome.replace('_', " "), d.titulo));
            // A descrição usa crases para nomes de parâmetro, que também ajudam.
            (d, nome, raizes(&d.descricao.replace('`', " ")))
        })
        .collect();
    let mut em_quantas = BTreeMap::<&str, usize>::new();
    for (_, nome, resto) in &fichas {
        for r in nome.union(resto) {
            *em_quantas.entry(r).or_default() += 1;
        }
    }
    let pedido = raizes(pedido);
    let mut v: Vec<(f64, &DescricaoFerramenta)> = fichas
        .iter()
        .filter(|(d, ..)| !fora.contains(&d.nome.as_str()))
        .map(|(d, nome, resto)| {
            let pontos = pedido
                .iter()
                .map(|r| {
                    let vezes = match (nome.contains(r), resto.contains(r)) {
                        (true, _) => 3.0,
                        (_, true) => 1.0,
                        _ => return 0.0,
                    };
                    vezes * (catalogo.len() as f64 / em_quantas[r.as_str()] as f64).ln()
                })
                .sum();
            (pontos, *d)
        })
        .filter(|(p, _)| *p > 0.0)
        .collect();
    v.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.nome.cmp(&b.1.nome)));
    v.into_iter().take(PARECIDAS).map(|(_, d)| d).collect()
}

/// Como quem não conhece a engine diz as coisas: começos de palavra e as ferramentas que resolvem.
const JEITO_DE_FALAR: &[(&str, &str)] = &[
    (
        "chov chuv nev garoa temporal tempest",
        "fonte_criar ambiente_definir",
    ),
    (
        "noit dia manha tard hora escur clar amanhe anoite nasc por sol lua",
        "ambiente_definir luz_criar",
    ),
    (
        "neblin nebli frio calor quent vento clima",
        "ambiente_definir",
    ),
    (
        "devag rapid lent veloc fort frac",
        "entidade_propriedade cena_aplicar_ops",
    ),
    (
        "maior menor grand pequen gira vira aume dimi estic",
        "entidade_mover entidade_propriedade",
    ),
    (
        "cor colo verde azul verm amar rosa roxo pret bran laran velh novo musg",
        "entidade_propriedade material_criar visual_criar luz_criar",
    ),
    ("bota poe colo coloc cria adic mais quero", "modelo_colocar"),
    (
        "casa predio muro pont merca acamp",
        "prefab_colocar modelo_colocar",
    ),
    ("arvo flore mato planta pinhe", "arvore_gerar"),
    ("pedra rocha", "rocha_gerar"),
    (
        "morro monta vale terre chao",
        "terreno_gerar entidade_propriedade",
    ),
    ("fogo fogu fuma faisc", "fonte_criar emissor_criar"),
    ("agua rio lago poca", "fonte_criar"),
    (
        "pesso gente bicho anima monst inimi homem mulhe boneco pelucia",
        "corpo_gerar modelo_colocar",
    ),
    ("tira some remov apag delet", "entidade_remover"),
    (
        "cima lado perto longe camer visao ver",
        "camera_definir camera_ativar print",
    ),
    (
        "ponto pontu ganh perd venc vito derr tempo vida placar moeda",
        "jogo_regra jogo_elemento jogo_gatilho jogo_variavel",
    ),
    (
        "encos toca chega entra clic aper",
        "jogo_gatilho jogo_regra",
    ),
    (
        "botao texto escre titul menu tela mensag",
        "ui_escrever jogo_elemento",
    ),
    ("musica trilha", "asset_musica"),
    ("som barul ruido", "asset_som"),
    ("fala voz narra", "asset_voz"),
    ("image foto desen icone fundo", "asset_imagem"),
    ("jogar joga abre roda", "jogo_abrir"),
    (
        "testa funci erro bug prob",
        "jogo_abrir partidas_jogar projeto_validar",
    ),
    ("salva guard", "cena_salvar"),
    ("desfa volta errei engan", "desfazer"),
    ("export manda amigo envia compar", "jogo_exportar"),
    (
        "zera recom reini comec",
        "jogo_respawn cena_carregar jogo_variavel",
    ),
    (
        "quant tem lista existe quais",
        "entidades_listar cameras_listar cena_ler",
    ),
];

/// Poucas ações para o modo em que a engine conduz: as do jeito de falar, as parecidas e as da parte.
pub(crate) fn candidatas<'a>(
    catalogo: &'a [DescricaoFerramenta],
    pedido: &str,
) -> Vec<&'a DescricaoFerramenta> {
    const MAX: usize = 16;
    let simples = sem_acento(pedido);
    let palavras: Vec<&str> = simples
        .split(|c: char| !c.is_alphanumeric())
        .filter(|p| p.len() > 2)
        .collect();
    let mut nomes: Vec<&str> = JEITO_DE_FALAR
        .iter()
        .filter(|(pistas, _)| {
            pistas
                .split(' ')
                .any(|x| palavras.iter().any(|p| p.starts_with(x)))
        })
        .flat_map(|(_, f)| f.split(' '))
        .collect();
    let proprias = proprias();
    let fora: Vec<&str> = proprias.iter().map(|p| p.nome.as_str()).collect();
    nomes.extend(
        parecidas(catalogo, pedido, &fora)
            .iter()
            .map(|d| d.nome.as_str()),
    );
    let conjunto = conjunto_do_pedido(pedido, false);
    nomes.extend(
        CONJUNTOS
            .iter()
            .filter(|c| c.nome == conjunto)
            .flat_map(|c| c.ferramentas),
    );
    let mut v: Vec<&DescricaoFerramenta> = Vec::new();
    for n in nomes {
        if v.len() < MAX
            && !v.iter().any(|d| d.nome == n)
            && let Some(d) = catalogo.iter().find(|d| d.nome == n)
        {
            v.push(d);
        }
    }
    v
}

/// A primeira frase de uma descrição, curta.
pub(crate) fn frase(t: &str) -> String {
    let f = t.split(". ").next().unwrap_or_default();
    if f.chars().count() <= 150 {
        f.to_string()
    } else {
        format!("{}...", f.chars().take(147).collect::<String>())
    }
}

/// As ferramentas de um conjunto, com as do próprio agente e o `trocar_ferramentas` para trocar.
pub(crate) fn escolher(
    catalogo: &[DescricaoFerramenta],
    conjunto: &str,
    missao: bool,
    pedido: &str,
) -> Vec<Ferramenta> {
    let do_conjunto = CONJUNTOS
        .iter()
        .find(|c| c.nome == conjunto)
        .map_or(&[][..], |c| c.ferramentas);
    let mut v: Vec<Ferramenta> = proprias()
        .into_iter()
        .filter(|p| match p.nome.as_str() {
            VERIFICAR | ROBO => missao || conjunto == "jogar",
            _ => true,
        })
        .collect();
    v.push(f(
        GUIA,
        "Troca as ferramentas à mão pelas de outra parte do trabalho e diz para que cada uma serve. Com `busca`, acha uma ferramenta por palavra.",
        objeto(
            json!({
                "parte": { "type": "string", "enum": nomes() },
                "busca": { "type": "string" }
            }),
            &[],
        ),
    ));
    v.push(f(
        CHAMAR,
        "Chama pelo nome uma ferramenta que não está à mão, achada com `trocar_ferramentas`.",
        objeto(
            json!({ "nome": { "type": "string" }, "argumentos": { "type": "object" } }),
            &["nome", "argumentos"],
        ),
    ));
    // Na ordem do conjunto, e não do catálogo: o prefixo fica igual entre as voltas.
    v.extend(
        do_conjunto
            .iter()
            .filter_map(|n| catalogo.iter().find(|d| d.nome == *n))
            .filter(|d| !d.nome.is_empty())
            .map(de_catalogo),
    );
    let ja: Vec<&str> = v.iter().map(|f| f.nome.as_str()).collect();
    // As do próprio agente também estão no catálogo; as que ficaram fora ficaram de propósito.
    let proprias = proprias();
    let fora: Vec<&str> = ja
        .into_iter()
        .chain(proprias.iter().map(|p| p.nome.as_str()))
        .collect();
    let mais: Vec<Ferramenta> = parecidas(catalogo, pedido, &fora)
        .into_iter()
        .map(de_catalogo)
        .collect();
    v.extend(mais);
    v
}

/// Resposta do `trocar_ferramentas`: o conjunto novo (se pedido) e o texto.
pub(crate) fn guia(catalogo: &[DescricaoFerramenta], a: &Value) -> (Option<&'static str>, String) {
    if let Some(b) = a["busca"].as_str().filter(|b| !b.trim().is_empty()) {
        return (None, buscar(catalogo, b));
    }
    let Some(c) = CONJUNTOS
        .iter()
        .find(|c| Some(c.nome) == a["parte"].as_str())
    else {
        let partes: Vec<String> = CONJUNTOS
            .iter()
            .map(|c| format!("- {}: {}", c.nome, c.sobre))
            .collect();
        return (None, format!("Partes do trabalho:\n{}", partes.join("\n")));
    };
    let linhas: Vec<String> = c
        .ferramentas
        .iter()
        .filter_map(|n| catalogo.iter().find(|d| d.nome == *n))
        .map(|d| format!("- {}: {}", d.nome, curta(&d.descricao)))
        .collect();
    (
        Some(c.nome),
        format!("Agora à mão, para {}:\n{}", c.sobre, linhas.join("\n")),
    )
}

/// `plano_definir` sobre um plano.
pub(crate) fn plano_definir(p: &mut Plano, a: &Value) -> Result<(), String> {
    serde_json::from_value::<Vec<Etapa>>(a["etapas"].clone())
        .map_err(|e| e.to_string())
        .and_then(|e| p.definir(e))
}

/// `plano_marcar` sobre um plano. Devolve se a situação mudou.
pub(crate) fn plano_marcar(p: &mut Plano, a: &Value) -> Result<bool, String> {
    let texto = |k: &str| a[k].as_str().unwrap_or_default();
    serde_json::from_value::<EstadoEtapa>(a["estado"].clone())
        .map_err(|e| e.to_string())
        .and_then(|e| p.marcar(texto("id"), e, texto("nota")))
}

pub(crate) fn sem_acento(t: &str) -> String {
    t.to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' => 'a',
            'é' | 'ê' => 'e',
            'í' => 'i',
            'ó' | 'ô' | 'õ' => 'o',
            'ú' => 'u',
            'ç' => 'c',
            c => c,
        })
        .collect()
}

/// Busca do `trocar_ferramentas`: até seis, as que casam com mais palavras primeiro.
pub(crate) fn buscar(catalogo: &[DescricaoFerramenta], texto: &str) -> String {
    let texto = sem_acento(texto);
    let palavras: Vec<&str> = texto.split_whitespace().filter(|p| p.len() > 1).collect();
    let mut v: Vec<(usize, &DescricaoFerramenta)> = catalogo
        .iter()
        .map(|d| {
            let nome = sem_acento(&d.nome);
            let tudo = sem_acento(&format!("{} {} {}", d.nome, d.titulo, d.descricao));
            let pontos = palavras
                .iter()
                .map(|p| usize::from(tudo.contains(p)) + 2 * usize::from(nome.contains(p)))
                .sum();
            (pontos, d)
        })
        .filter(|(p, _)| *p > 0)
        .collect();
    v.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.nome.cmp(&b.1.nome)));
    if v.is_empty() {
        let grupos: Vec<&str> = catalogo.iter().map(|d| d.nome.as_str()).collect();
        return format!("Nada casa com isso. Todas: {}", grupos.join(", "));
    }
    v.iter()
        .take(6)
        .map(|(_, d)| {
            format!(
                "{}: {}\nargumentos: {}",
                d.nome,
                curta(&d.descricao),
                d.esquema
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

#[cfg(test)]
mod testes {
    use super::*;
    use mcp::ToolGroup;

    fn catalogo(n: usize) -> Vec<DescricaoFerramenta> {
        (0..n)
            .map(|i| DescricaoFerramenta {
                nome: if i == 0 {
                    "arquivo_ler".into()
                } else {
                    format!("extra_{i}")
                },
                titulo: String::new(),
                descricao: if i == 5 {
                    "Pinta o céu".into()
                } else {
                    "x".repeat(300)
                },
                esquema: json!({ "type": "object" }),
                grupo: ToolGroup::Leitura,
                somente_leitura: true,
            })
            .collect()
    }

    fn servidor_completo() -> (mcp::McpServer, std::path::PathBuf) {
        let pasta = std::env::temp_dir().join(format!("evengia-catalogo-{}", std::process::id()));
        std::fs::create_dir_all(&pasta).unwrap();
        let s = mcp::McpServer::new(mcp::McpConfig::new(&pasta)).unwrap();
        // As definições não precisam da engine aberta.
        let fonte = mcp::FonteEngine::sob_demanda(|| Err("sem engine no teste".into()));
        s.adicionar_provedor(std::sync::Arc::new(mcp::EngineToolsProvider::com_fonte(
            fonte,
            s.sandbox().clone(),
        )))
        .unwrap();
        for p in crate::provedores() {
            s.adicionar_provedor(p).unwrap();
        }
        (s, pasta)
    }

    #[test]
    fn conjuntos_sao_pequenos_e_existem_no_catalogo() {
        let (s, _) = servidor_completo();
        let catalogo = mcp::Catalogo::novo(&s, "teste").ferramentas();
        for c in CONJUNTOS {
            for n in c.ferramentas {
                assert!(
                    catalogo.iter().any(|d| d.nome == *n),
                    "{}: `{n}` não existe",
                    c.nome
                );
            }
            let v = escolher(&catalogo, c.nome, true, "");
            assert!(v.len() <= 20, "{}: {}", c.nome, v.len());
            assert!(tamanho(&v) < 6000, "{}: {} tokens", c.nome, tamanho(&v));
        }
    }

    /// Um pedido por ferramenta: a certa tem de estar à mão, sem o modelo precisar procurar.
    #[test]
    fn a_ferramenta_certa_costuma_estar_a_mao() {
        let (s, _) = servidor_completo();
        let catalogo = mcp::Catalogo::novo(&s, "teste").ferramentas();
        let casos: Vec<Value> =
            serde_json::from_str(include_str!("../examples/dados/suite.json")).unwrap();
        let falta: Vec<&str> = casos
            .iter()
            .filter_map(|c| {
                let (pedido, nome) = (c["pedido"].as_str()?, c["ferramenta"].as_str()?);
                let v = escolher(&catalogo, conjunto_do_pedido(pedido, false), false, pedido);
                (!v.iter().any(|f| f.nome == nome)).then_some(nome)
            })
            .collect();
        assert!(
            falta.len() * 10 <= casos.len(),
            "{} de {}: {falta:?}",
            falta.len(),
            casos.len()
        );
    }

    /// Nos dois jeitos de pedir, uma ferramenta que atende está entre as poucas oferecidas.
    #[test]
    fn candidatas_atendem_quem_conhece_e_quem_nao_conhece() {
        let (s, _) = servidor_completo();
        let catalogo = mcp::Catalogo::novo(&s, "teste").ferramentas();
        for (casos, minimo) in [
            (include_str!("../examples/dados/suite.json"), 85),
            (include_str!("../examples/dados/suite_livre.json"), 90),
        ] {
            let casos: Vec<Value> = serde_json::from_str(casos).unwrap();
            let falta: Vec<&str> = casos
                .iter()
                .filter_map(|c| {
                    let pedido = c["pedido"].as_str()?;
                    let v = candidatas(&catalogo, pedido);
                    assert!(v.len() <= 16);
                    let serve = |n: &Value| v.iter().any(|d| n == d.nome.as_str());
                    let ok = serve(&c["ferramenta"])
                        || c["servem"].as_array().is_some_and(|l| l.iter().any(serve));
                    (!ok).then_some(pedido)
                })
                .collect();
            assert!(
                (casos.len() - falta.len()) * 100 >= minimo * casos.len(),
                "{} de {}: {falta:?}",
                falta.len(),
                casos.len()
            );
        }
    }

    #[test]
    fn pedido_escolhe_o_conjunto() {
        for (pedido, conjunto) in [
            ("Coloque três caixas na cena", "cena"),
            ("Gere uma música calma", "assets"),
            ("Mude a condição de vitória", "regras"),
            ("Faça uma cadeira no Blender", "blender"),
            ("oi", "cena"),
        ] {
            assert_eq!(conjunto_do_pedido(pedido, false), conjunto, "{pedido}");
        }
        assert_eq!(conjunto_do_pedido("um jogo de corrida", true), "projeto");
    }

    /// O agente do chat e um cliente MCP têm as mesmas ferramentas, com o mesmo texto e os mesmos
    /// argumentos. Só `perguntar_usuario` é do chat: o cliente MCP já conversa com o usuário.
    #[test]
    fn catalogo_do_agente_e_o_do_mcp_sao_o_mesmo() {
        let (s, _) = servidor_completo();
        let no_mcp = mcp::Catalogo::novo(&s, "teste").ferramentas();
        // O agente alcança qualquer uma pelo nome; as próprias dele têm de estar no servidor, iguais.
        for p in proprias().iter().filter(|p| p.nome != PERGUNTAR) {
            let d = no_mcp.iter().find(|d| d.nome == p.nome);
            let d = d.unwrap_or_else(|| panic!("falta `{}` no MCP", p.nome));
            assert_eq!((&d.descricao, &d.esquema), (&p.descricao, &p.esquema));
        }
        assert!(no_mcp.iter().any(|d| d.nome == crate::partidas::JOGAR));
    }

    #[test]
    fn busca_ignora_acento() {
        assert!(buscar(&catalogo(10), "ceu").starts_with("extra_5"));
        assert!(buscar(&catalogo(3), "zzz").contains("arquivo_ler"));
    }
}
