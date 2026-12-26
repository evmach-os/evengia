//! Planejador local por regras (sem LLM): interpreta o pedido em português por palavras-chave e
//! monta uma fase jogável só com operações do compositor.
//!
//! Palavras reconhecidas (sem acento ou com): vila/aldeia/vilarejo/povoado; ribeirinha/rio/
//! riacho/córrego/margem; ponte (quebrada/destruída/caída ou inteira); floresta/bosque/mata/
//! árvores; montanha/morro/colina/serra; acampamento/fogueira; mercado/feira; missão de
//! resgate/salvar/refém/perdido, escolta/escoltar/proteger, coleta/coletar/colher/juntar;
//! inimigos/lobos/bandidos/javalis/ursos; chuva/tempestade; noite/noturna/escuro; fogo/
//! incêndio/chamas; casas de pedra.
//!
//! Desenho da fase (3D, Y para cima; `S` = meia largura da área jogável, tirada dos limites da
//! cena): o jogador nasce na vila, a oeste; o rio corre ao longo de Z no meio do mapa, fundo
//! (correnteza mata) com um **vau** raso — rio acima quando a ponte está quebrada, logo abaixo
//! dela quando está inteira; do outro lado ficam o NPC a resgatar (ou as ervas a coletar, ou o
//! mirante), o acampamento, a floresta, a montanha e os inimigos. Objetivos: atravessar →
//! resgatar (diálogo) → voltar à vila; vitória com todos os objetivos; derrotas por tempo e por
//! mortes. Em 2D, a mesma lógica num corte lateral: o rio é uma vala estreita que se atravessa
//! pulando.

use super::{ContextoProjeto, MudancaProposta, Rascunho};
use game::GameRules;
use serde_json::json;
use sim_core::{Dim, Quat, Transform, Vec3};
use std::collections::BTreeSet;
use world::{
    Ambiente, CameraDef, CameraMode, CameraOp, EntityKind, Region, Scene, SceneEntity, SceneOp,
    SourceDef, Value, ValueMap,
};

/// Missão pedida.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Missao {
    Resgate,
    Escolta,
    Coleta,
    Exploracao,
}

/// O que o pedido quer.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Intencao {
    pub vila: bool,
    pub rio: bool,
    pub ponte: bool,
    pub ponte_quebrada: bool,
    pub floresta: bool,
    pub montanha: bool,
    pub acampamento: bool,
    pub mercado: bool,
    pub missao: Missao,
    pub inimigos: Option<String>,
    pub chuva: bool,
    pub noite: bool,
    pub fogo: bool,
    pub pedra: bool,
}

/// Tira acentos e passa para minúsculas.
pub(crate) fn normalizar(t: &str) -> String {
    t.to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            outro => outro,
        })
        .collect()
}

/// Lê a intenção do pedido.
pub(crate) fn interpretar(pedido: &str) -> Intencao {
    let t = normalizar(pedido);
    let tem = |ws: &[&str]| ws.iter().any(|w| t.contains(w));
    let missao = if tem(&["resgat", "salvar", "refem", "perdid", "sequestr"]) {
        Missao::Resgate
    } else if tem(&["escolt", "proteg", "acompanh"]) {
        Missao::Escolta
    } else if tem(&["colet", "colher", "junt", "recolh", "busque", "ervas"]) {
        Missao::Coleta
    } else {
        Missao::Exploracao
    };
    let inimigos = if tem(&["javali"]) {
        Some("javali".to_string())
    } else if tem(&["urso"]) {
        Some("urso".to_string())
    } else if tem(&["inimig", "lobo", "bandid", "monstr", "ameaca"]) {
        Some("lobo".to_string())
    } else {
        None
    };
    let ponte = tem(&["ponte"]);
    Intencao {
        vila: tem(&["vila", "aldeia", "vilarejo", "povoado", "cidade", "casas"]),
        rio: tem(&["ribeirinh", "rio", "riacho", "corrego", "margem", "agua"]) || ponte,
        ponte,
        ponte_quebrada: ponte && tem(&["quebrad", "destruid", "caid", "danificad", "partid"]),
        floresta: tem(&["floresta", "bosque", "mata ", "arvore", "matas"]),
        montanha: tem(&["montanha", "morro", "colina", "serra"]),
        acampamento: tem(&["acampamento", "fogueira", "barraca"]),
        mercado: tem(&["mercado", "feira"]),
        missao,
        inimigos,
        chuva: tem(&["chuva", "tempestade", "chuvos"]),
        noite: tem(&["noite", "noturn", "escuro", "lua"]),
        fogo: tem(&["fogo", "incendio", "chamas", "queimad"]),
        pedra: tem(&["de pedra", "pedras"]),
    }
}

/// Monta as operações.
struct Montador<'a> {
    ctx: &'a ContextoProjeto,
    dim: Dim,
    usados: BTreeSet<String>,
    ops: Vec<MudancaProposta>,
    avisos: Vec<String>,
}

fn v(p: Vec3) -> serde_json::Value {
    json!([p.x, p.y, p.z])
}

impl Montador<'_> {
    fn pt(&self, u: f32, y: f32, w: f32) -> Vec3 {
        if self.dim == Dim::D3 {
            Vec3::new(u, y, w)
        } else {
            Vec3::new(u, y, 0.0)
        }
    }

    fn id(&mut self, base: &str) -> String {
        let mut id = base.to_string();
        let mut n = 2;
        while self.usados.contains(&id) {
            id = format!("{base}_{n}");
            n += 1;
        }
        self.usados.insert(id.clone());
        id
    }

    fn push(&mut self, op: SceneOp, descricao: impl Into<String>, categoria: &str) {
        self.ops.push(MudancaProposta {
            op,
            descricao: descricao.into(),
            categoria: categoria.to_string(),
            aceita: None,
        });
    }

    fn jogo(&mut self, j: serde_json::Value, descricao: impl Into<String>) {
        self.push(SceneOp::Jogo(j), descricao, "jogo");
    }

    fn prefab(&self, nome: &str) -> Option<String> {
        self.ctx
            .prefabs
            .iter()
            .find(|p| {
                p.nome == nome
                    || p.caminho.ends_with(&format!("/{nome}.prefab.ron"))
                    || p.caminho == format!("{nome}.prefab.ron")
            })
            .map(|p| p.caminho.clone())
    }

    fn material(&self, preferido: &str, reserva: &str) -> String {
        if self.ctx.materiais.is_empty() || self.ctx.materiais.iter().any(|m| m == preferido) {
            preferido.to_string()
        } else {
            reserva.to_string()
        }
    }

    fn marcador(
        &mut self,
        base: &str,
        nome: &str,
        tipo: &str,
        pos: Vec3,
        tags: &[&str],
        props: ValueMap,
        descricao: &str,
        categoria: &str,
    ) -> String {
        let id = self.id(base);
        let e = SceneEntity::new(
            &id,
            EntityKind::Marcador {
                tipo: tipo.into(),
                props,
            },
        )
        .named(nome)
        .at(pos)
        .with_tags(tags);
        self.push(
            SceneOp::AdicionarEntidade {
                entidade: e,
                indice: None,
            },
            descricao,
            categoria,
        );
        id
    }

    fn colocar(
        &mut self,
        prefab: &str,
        base_id: &str,
        nome: &str,
        pos: Vec3,
        params: ValueMap,
        descricao: &str,
    ) -> Option<String> {
        let Some(caminho) = self.prefab(prefab) else {
            self.avisos.push(format!(
                "o projeto não tem o prefab '{prefab}': {descricao} ficou de fora"
            ));
            return None;
        };
        let id = self.id(base_id);
        self.push(
            SceneOp::ColocarPrefab {
                id: Some(id.clone()),
                caminho,
                params,
                transform: Transform::from_translation(pos),
                nome: nome.into(),
            },
            descricao,
            "construção",
        );
        Some(id)
    }
}

/// Parâmetros do desenho.
struct Desenho {
    s: f32,
    rio_x: f32,
    z_vau: f32,
    z_ponte: f32,
    prof_rio: f32,
    prof_vau: f32,
    nivel: f32,
    montanha: Option<(f32, f32)>,
}

impl Desenho {
    fn vau(&self, z: f32) -> f32 {
        // 1 dentro do vau, 0 fora, transição de 1 m.
        let d = (z - self.z_vau).abs();
        (1.0 - (d - 2.5).max(0.0)).clamp(0.0, 1.0)
    }

    /// Altura do chão em (x, z) (3D).
    fn altura(&self, x: f32, z: f32, rio: bool) -> f32 {
        let mut h = 0.0;
        if rio {
            let ax = (x - self.rio_x).abs();
            let f = if ax <= 2.5 {
                1.0
            } else if ax < 3.5 {
                3.5 - ax
            } else {
                0.0
            };
            let fv = self.vau(z);
            let prof = self.prof_rio * (1.0 - fv) + self.prof_vau * fv;
            h -= prof * f;
        }
        if let Some((mx, mz)) = self.montanha {
            let d2 = (x - mx).powi(2) + (z - mz).powi(2);
            h += 7.0 * (-d2 / (2.0 * 6.0 * 6.0)).exp();
        }
        h
    }

    /// Altura do chão em x (2D): vala estreita do rio.
    fn altura_2d(&self, x: f32, rio: bool) -> f32 {
        if rio && (x - self.rio_x).abs() <= 1.25 {
            -self.prof_rio
        } else {
            0.0
        }
    }
}

/// Planeja a fase do pedido sobre a cena do contexto.
pub(crate) fn planejar(pedido: &str, ctx: &ContextoProjeto) -> Rascunho {
    let it = interpretar(pedido);
    let cena: &Scene<GameRules> = &ctx.cena;
    let dim = cena.dim;
    let (s, sem_limites) = match cena.sim.bounds {
        Some(b) => {
            let meia = if dim == Dim::D3 {
                (b.max.x - b.min.x).min(b.max.z - b.min.z) * 0.5
            } else {
                (b.max.x - b.min.x) * 0.5
            };
            ((meia - 4.0).clamp(12.0, 40.0), false)
        }
        None => (25.0, true),
    };
    let mut m = Montador {
        ctx,
        dim,
        usados: cena.entity_ids().into_iter().collect(),
        ops: Vec::new(),
        avisos: Vec::new(),
    };
    if sem_limites {
        m.avisos.push(
            "a cena não tem limites de simulação: a fase usa uma área de 50 × 50 m em volta da origem"
                .into(),
        );
    }
    let d = Desenho {
        s,
        rio_x: 0.0,
        // Ponte inteira: o vau fica sob ela; senão, rio acima.
        z_vau: if it.ponte && !it.ponte_quebrada {
            -0.2 * s
        } else {
            0.6 * s
        },
        z_ponte: -0.2 * s,
        prof_rio: 1.8,
        prof_vau: 0.35,
        nivel: -0.15,
        montanha: it.montanha.then_some((0.8 * s, -0.85 * s)),
    };
    let titulo = titulo_da_fase(&it);
    m.push(
        SceneOp::DefinirPropriedade {
            id: None,
            caminho: "nome".into(),
            valor: Some(Value::Text(titulo.clone())),
        },
        format!("Nome da fase: {titulo}"),
        "cena",
    );
    m.push(
        SceneOp::DefinirPropriedade {
            id: None,
            caminho: "descricao".into(),
            valor: Some(Value::Text(format!(
                "Rascunho gerado do pedido: \"{pedido}\""
            ))),
        },
        "Descrição da fase com o pedido",
        "cena",
    );
    terreno(&mut m, &it, &d);
    if it.rio {
        rio(&mut m, &d);
    }
    construcoes(&mut m, &it, &d);
    let jogador = jogador(&mut m, &d);
    missao(&mut m, &it, &d, &jogador);
    ambiente(&mut m, &it, &d);
    camera(&mut m, &jogador);
    let resumo = resumo(&it, &m.ops);
    Rascunho {
        pedido: pedido.to_string(),
        backend: "regras".into(),
        resumo,
        operacoes: m.ops,
        avisos: m.avisos,
    }
}

fn titulo_da_fase(it: &Intencao) -> String {
    let lugar = match (it.vila, it.rio) {
        (true, true) => "Vila ribeirinha",
        (true, false) => "Vila",
        (false, true) => "Margens do rio",
        _ if it.floresta => "Floresta",
        _ if it.montanha => "Pé da montanha",
        _ => "Campo aberto",
    };
    let missao = match it.missao {
        Missao::Resgate => "o resgate",
        Missao::Escolta => "a escolta",
        Missao::Coleta => "a coleta",
        Missao::Exploracao => "a travessia",
    };
    format!("{lugar}: {missao}")
}

fn resumo(it: &Intencao, ops: &[MudancaProposta]) -> String {
    let mut partes = Vec::new();
    if it.vila {
        partes.push("vila na margem oeste");
    }
    if it.rio {
        partes.push("rio fundo com vau raso rio acima");
    }
    if it.ponte {
        partes.push(if it.ponte_quebrada {
            "ponte quebrada"
        } else {
            "ponte inteira"
        });
    }
    if it.floresta {
        partes.push("floresta");
    }
    if it.montanha {
        partes.push("montanha");
    }
    if it.acampamento || it.fogo {
        partes.push("acampamento");
    }
    if it.mercado {
        partes.push("mercado");
    }
    if it.inimigos.is_some() {
        partes.push("território de inimigos");
    }
    if it.chuva {
        partes.push("chuva");
    }
    if it.noite {
        partes.push("noite");
    }
    let missao = match it.missao {
        Missao::Resgate => "missão de resgate: atravessar, acalmar o aldeão e trazê-lo de volta",
        Missao::Escolta => "missão de escolta: atravessar, encontrar o viajante e levá-lo à vila",
        Missao::Coleta => "missão de coleta: atravessar, colher 3 ervas e voltar",
        Missao::Exploracao => "missão: atravessar e chegar ao mirante",
    };
    format!(
        "{}; {missao}; vitória ao concluir os objetivos, derrota por tempo ou por 3 mortes ({} operações)",
        partes.join(", "),
        ops.len()
    )
}

fn terreno(m: &mut Montador, it: &Intencao, d: &Desenho) {
    let material = m.material("grama", "terra");
    let precisa_relevo = it.rio || it.montanha;
    if !precisa_relevo {
        let id = m.id("chao");
        let mut p = ValueMap::new();
        p.insert("material".into(), Value::Text(material.clone()));
        m.push(
            SceneOp::AdicionarEntidade {
                entidade: SceneEntity::new(
                    &id,
                    EntityKind::Gerador {
                        tipo: "plano".into(),
                        params: Value::Map(p),
                    },
                )
                .named("Chão"),
                indice: None,
            },
            format!("Chão plano de {material}"),
            "terreno",
        );
        return;
    }
    let s = d.s;
    let celula = 1.0f32;
    let (nx, nz, origem) = if m.dim == Dim::D3 {
        let n = (2.0 * (s + 2.0) / celula).ceil() as i64 + 1;
        (n, n, Vec3::new(-s - 2.0, 0.0, -s - 2.0))
    } else {
        let n = (2.0 * (s + 2.0) / celula).ceil() as i64 + 1;
        (n, 2, Vec3::new(-s - 2.0, 0.0, -0.5))
    };
    let mut alturas = Vec::with_capacity((nx * nz) as usize);
    for k in 0..nz {
        for i in 0..nx {
            let x = origem.x + i as f32 * celula;
            let z = origem.z + k as f32 * celula;
            let h = if m.dim == Dim::D3 {
                d.altura(x, z, it.rio)
            } else {
                d.altura_2d(x, it.rio)
            };
            alturas.push(Value::Float(((h * 100.0).round() / 100.0) as f64));
        }
    }
    let mut p = ValueMap::new();
    p.insert("material".into(), Value::Text(material.clone()));
    p.insert("nx".into(), Value::Int(nx));
    p.insert("nz".into(), Value::Int(nz));
    p.insert("celula".into(), Value::Float(celula as f64));
    p.insert("alturas".into(), Value::List(alturas));
    let id = m.id("terreno");
    let mut desc = format!("Terreno de {material} ({nx}×{nz} alturas de 1 m)");
    if it.rio {
        desc.push_str(", com o leito do rio e o vau");
    }
    if it.montanha {
        desc.push_str(", com uma montanha a nordeste");
    }
    m.push(
        SceneOp::AdicionarEntidade {
            entidade: SceneEntity::new(
                &id,
                EntityKind::Gerador {
                    tipo: "mapa_alturas".into(),
                    params: Value::Map(p),
                },
            )
            .named("Terreno")
            .at(origem),
            indice: None,
        },
        desc,
        "terreno",
    );
}

fn rio(m: &mut Montador, d: &Desenho) {
    let s = d.s;
    let mut p = ValueMap::new();
    let (desc, pos) = if m.dim == Dim::D3 {
        p.insert("tipo".into(), Value::Text("lago".into()));
        p.insert(
            "contorno".into(),
            Value::List(vec![
                Value::Vec3(Vec3::new(d.rio_x - 3.5, 0.0, -s - 2.0)),
                Value::Vec3(Vec3::new(d.rio_x + 3.5, 0.0, -s - 2.0)),
                Value::Vec3(Vec3::new(d.rio_x + 3.5, 0.0, s + 2.0)),
                Value::Vec3(Vec3::new(d.rio_x - 3.5, 0.0, s + 2.0)),
            ]),
        );
        p.insert("profundidade_max".into(), Value::Float(2.5));
        p.insert("espacamento".into(), Value::Float(0.6));
        p.insert("max_particulas".into(), Value::Int(5000));
        (
            "Água do rio: fundo no leito, raso no vau",
            Vec3::new(0.0, d.nivel, 0.0),
        )
    } else {
        p.insert("tipo".into(), Value::Text("caixa".into()));
        p.insert(
            "meia".into(),
            Value::Vec3(Vec3::new(1.2, (d.prof_rio + d.nivel) * 0.5, 0.5)),
        );
        p.insert("espacamento".into(), Value::Float(0.25));
        (
            "Água na vala do rio",
            Vec3::new(d.rio_x, -d.prof_rio + (d.prof_rio + d.nivel) * 0.5, 0.0),
        )
    };
    let material = m.material("agua", "agua");
    p.insert("material".into(), Value::Text(material));
    let id = m.id("rio");
    m.push(
        SceneOp::AdicionarEntidade {
            entidade: SceneEntity::new(
                &id,
                EntityKind::Gerador {
                    tipo: "agua".into(),
                    params: Value::Map(p),
                },
            )
            .named("Rio")
            .at(pos),
            indice: None,
        },
        desc,
        "água",
    );
    let areia = m.material("areia", "terra");
    let pid = m.id("margens");
    let regiao = if m.dim == Dim::D3 {
        Region::Caixa {
            min: Vec3::new(d.rio_x - 4.5, -3.0, -s - 2.0),
            max: Vec3::new(d.rio_x + 4.5, 0.5, s + 2.0),
        }
    } else {
        Region::Caixa {
            min: Vec3::new(d.rio_x - 2.5, -3.0, -1.0),
            max: Vec3::new(d.rio_x + 2.5, 0.5, 1.0),
        }
    };
    m.push(
        SceneOp::PintarMaterial {
            id: Some(pid),
            regiao,
            material: areia.clone(),
            apenas: None,
            transform: Transform::IDENTITY,
        },
        format!("Pinta as margens do rio de {areia}"),
        "terreno",
    );
    // Correnteza: quem entra no rio fundo é levado (fora do vau).
    let gatilhos: Vec<(String, Vec3, Vec3)> = if m.dim == Dim::D3 {
        let sul0 = -s - 2.0;
        let sul1 = d.z_vau - 2.5;
        let norte0 = d.z_vau + 2.5;
        let norte1 = s + 2.0;
        vec![
            (
                "correnteza_sul".into(),
                Vec3::new(d.rio_x, 0.0, (sul0 + sul1) * 0.5),
                Vec3::new(2.4, 2.5, (sul1 - sul0) * 0.5),
            ),
            (
                "correnteza_norte".into(),
                Vec3::new(d.rio_x, 0.0, (norte0 + norte1) * 0.5),
                Vec3::new(2.4, 2.5, (norte1 - norte0) * 0.5),
            ),
        ]
    } else {
        vec![(
            "correnteza".into(),
            Vec3::new(d.rio_x, -1.0, 0.0),
            Vec3::new(1.2, 1.2, 1.0),
        )]
    };
    for (gid, c, meia) in gatilhos {
        let gid = m.id(&gid);
        m.jogo(
            json!({"Adicionar": {"elemento": {"Gatilho": {
                "id": gid,
                "nome": "Correnteza do rio",
                "volume": {"Caixa": {"centro": v(c), "meia": v(meia)}},
                "ao_entrar": [
                    {"Falar": {"falante": "@ator", "texto": "A correnteza me leva!", "duracao_s": 1.0}},
                    {"Matar": {}}
                ]
            }}}}),
            format!("Gatilho '{gid}': a correnteza do rio fundo mata quem entra"),
        );
    }
}

fn construcoes(m: &mut Montador, it: &Intencao, d: &Desenho) {
    let s = d.s;
    let material = if it.pedra { "pedra" } else { "madeira" };
    if it.vila {
        let casas = [
            (-0.55 * s, -0.55 * s),
            (-0.82 * s, -0.05 * s),
            (-0.5 * s, 0.38 * s),
        ];
        for (k, (x, z)) in casas.iter().enumerate() {
            let mut p = ValueMap::new();
            p.insert("material".into(), Value::Text(material.into()));
            p.insert(
                "com_chamine".into(),
                Value::Bool(material == "pedra" && k == 0),
            );
            let pos = m.pt(*x, 0.0, *z);
            let pos = if m.dim == Dim::D2 {
                Vec3::new(-s + 3.0 + k as f32 * 5.0, 0.0, 0.0)
            } else {
                pos
            };
            m.colocar(
                "casa",
                &format!("casa{}", k + 1),
                &format!("Casa {}", k + 1),
                pos,
                p,
                &format!("Casa de {material} {} da vila", k + 1),
            );
        }
    }
    if it.mercado {
        let mut p = ValueMap::new();
        p.insert("barracas".into(), Value::Int(3));
        let pos = if m.dim == Dim::D3 {
            Vec3::new(-0.62 * s, 0.0, 0.72 * s)
        } else {
            Vec3::new(-0.45 * s, 0.0, 0.0)
        };
        m.colocar("mercado", "mercado", "Mercado", pos, p, "Mercado da vila");
    }
    if it.ponte && m.dim == Dim::D2 {
        // No corte lateral os pilares da ponte fechariam o caminho: o rio se atravessa pulando.
        m.avisos.push(
            "a ponte não cabe no corte 2D (os pilares bloqueiam o chão): o rio é uma vala que se atravessa pulando"
                .into(),
        );
    } else if it.ponte {
        let mut p = ValueMap::new();
        p.insert("quebrada".into(), Value::Bool(it.ponte_quebrada));
        p.insert("material".into(), Value::Text("madeira".into()));
        // Pilares nas margens; o tabuleiro fica alto (2 m) sobre o rio. Inteira, o rio é raso
        // logo abaixo dela (o vau fica na ponte); quebrada, o vau fica rio acima.
        let pos = Vec3::new(d.rio_x, 0.0, d.z_ponte);
        m.colocar(
            "ponte",
            "ponte",
            if it.ponte_quebrada {
                "Ponte quebrada"
            } else {
                "Ponte"
            },
            pos,
            p,
            if it.ponte_quebrada {
                "Ponte de madeira quebrada no meio (não dá para atravessar)"
            } else {
                "Ponte de madeira sobre o rio (a água é rasa sob ela)"
            },
        );
    }
    if it.acampamento || it.fogo {
        let mut p = ValueMap::new();
        p.insert("acesa".into(), Value::Bool(it.fogo || it.noite));
        p.insert("tendas".into(), Value::Int(2));
        let pos = if m.dim == Dim::D3 {
            Vec3::new(0.62 * s, 0.0, 0.78 * s)
        } else {
            Vec3::new(0.75 * s, 0.0, 0.0)
        };
        m.colocar(
            "acampamento",
            "acampamento",
            "Acampamento",
            pos,
            p,
            "Acampamento com fogueira na outra margem",
        );
    }
    if it.floresta {
        let pontos: &[(f32, f32)] = if m.dim == Dim::D3 {
            &[
                (0.3, 0.3),
                (0.85, 0.15),
                (0.9, -0.55),
                (0.35, -0.8),
                (0.95, 0.55),
            ]
        } else {
            &[(0.4, 0.0), (0.9, 0.0)]
        };
        for (k, (fx, fz)) in pontos.iter().enumerate() {
            let id = m.id(&format!("arvore{}", k + 1));
            let mut p = ValueMap::new();
            p.insert("especie".into(), Value::Text("Pinheiro".into()));
            p.insert("idade_anos".into(), Value::Float(5.0));
            p.insert("seed".into(), Value::Int(k as i64 + 1));
            p.insert("folhas".into(), Value::Bool(false));
            let pos = m.pt(fx * s, 0.0, fz * s);
            m.push(
                SceneOp::AdicionarEntidade {
                    entidade: SceneEntity::new(
                        &id,
                        EntityKind::Gerador {
                            tipo: "arvore".into(),
                            params: Value::Map(p),
                        },
                    )
                    .named(&format!("Pinheiro {}", k + 1))
                    .at(pos)
                    .with_tags(&["no_chao"]),
                    indice: None,
                },
                format!("Pinheiro {} da floresta", k + 1),
                "construção",
            );
        }
    }
    if let Some(especie) = &it.inimigos {
        let pos = if m.dim == Dim::D3 {
            Vec3::new(0.78 * s, 0.0, -0.05 * s)
        } else {
            Vec3::new(0.9 * s, 0.0, 0.0)
        };
        let mut p = ValueMap::new();
        p.insert("especie".into(), Value::Text(especie.clone()));
        p.insert("inimigos".into(), Value::Int(2));
        p.insert("dificuldade".into(), Value::Text("facil".into()));
        p.insert("raio_gatilho".into(), Value::Float(6.0));
        let colocado = m.colocar(
            "encontro_inimigos",
            "inimigos",
            "Inimigos",
            pos,
            p,
            &format!("Encontro com {especie}s na outra margem"),
        );
        if colocado.is_some() {
            let gid = m.id("territorio_inimigos");
            m.jogo(
                json!({"Adicionar": {"elemento": {"Gatilho": {
                    "id": gid,
                    "nome": "Território dos inimigos",
                    "volume": {"Esfera": {"centro": v(pos + Vec3::Y), "raio": 4.0}},
                    "ao_permanecer": {"segundos": 1.0, "repetir": true, "efeitos": [{"Dano": {"quantidade": 25.0}}]}
                }}}}),
                format!("Gatilho '{gid}': ficar perto dos {especie}s fere"),
            );
        }
    }
}

fn jogador(m: &mut Montador, d: &Desenho) -> String {
    let s = d.s;
    let pos = if m.dim == Dim::D3 {
        Vec3::new(-0.68 * s, 1.0, -0.2 * s)
    } else {
        Vec3::new(-0.3 * s, 1.0, 0.0)
    };
    let mut props = ValueMap::new();
    props.insert("vida".into(), Value::Float(100.0));
    let id = m.marcador(
        "jogador",
        "Jogador",
        "personagem",
        pos,
        &["jogador"],
        props,
        "Jogador na vila (marcador com movimento simples)",
        "personagem",
    );
    m.jogo(
        json!({"DefinirJogador": {"id": id}}),
        format!("'{id}' é o jogador"),
    );
    m.jogo(
        json!({"Adicionar": {"elemento": {"Movimento": {"id": "mov_jogador", "entidade": id, "velocidade": 4.0}}}}),
        "O jogador anda com a ação 'andar' (4 m/s)",
    );
    m.jogo(
        json!({"Adicionar": {"elemento": {"Spawn": {"id": "inicio", "tipo": "Jogador", "modelo": {"Entidade": {"id": id}}, "ponto": v(pos)}}}}),
        "Ponto de nascimento do jogador",
    );
    m.jogo(
        json!({"DefinirRespawn": {"respawn": {"ativo": true, "atraso_s": 1.0, "vida": 100.0}}}),
        "Renasce 1 s depois de morrer, no último checkpoint",
    );
    id
}

fn missao(m: &mut Montador, it: &Intencao, d: &Desenho, j: &str) {
    let s = d.s;
    let tres_d = m.dim == Dim::D3;
    // Regiões: a vila (oeste) e a outra margem (leste).
    let (vila_c, vila_m, leste_c, leste_m) = if tres_d {
        (
            Vec3::new((-s - 2.0 - 0.35 * s) * 0.5, 1.0, 0.0),
            Vec3::new((s + 2.0 - 0.35 * s) * 0.5, 3.0, s + 2.0),
            Vec3::new((4.0 + s + 2.0) * 0.5, 1.0, 0.0),
            Vec3::new((s + 2.0 - 4.0) * 0.5, 3.0, s + 2.0),
        )
    } else {
        (
            Vec3::new((-s - 2.0 - 0.15 * s) * 0.5, 1.0, 0.0),
            Vec3::new((s + 2.0 - 0.15 * s) * 0.5, 3.0, 1.0),
            Vec3::new((3.0 + s + 2.0) * 0.5, 1.0, 0.0),
            Vec3::new((s + 2.0 - 3.0) * 0.5, 3.0, 1.0),
        )
    };
    let vila = m.id("vila");
    m.jogo(
        json!({"Adicionar": {"elemento": {"Gatilho": {"id": vila, "nome": "Vila", "volume": {"Caixa": {"centro": v(vila_c), "meia": v(vila_m)}}}}}}),
        format!("Gatilho '{vila}': área da vila"),
    );
    let leste = m.id("margem_leste");
    m.jogo(
        json!({"Adicionar": {"elemento": {"Gatilho": {"id": leste, "nome": "Outra margem", "volume": {"Caixa": {"centro": v(leste_c), "meia": v(leste_m)}}}}}}),
        format!("Gatilho '{leste}': a outra margem do rio"),
    );
    if it.rio {
        let cp = if tres_d {
            Vec3::new(d.rio_x - 5.0, 1.0, d.z_vau)
        } else {
            Vec3::new(d.rio_x - 3.0, 1.0, 0.0)
        };
        m.jogo(
            json!({"Adicionar": {"elemento": {"Checkpoint": {"id": "cp_vau", "nome": "Beira do vau", "volume": {"Esfera": {"centro": v(cp), "raio": 2.5}}}}}}),
            "Checkpoint na beira do vau",
        );
    }
    let travessia_txt = if it.rio && it.ponte && it.ponte_quebrada {
        "Atravesse o rio (a ponte caiu: procure o vau rio acima)"
    } else if it.rio {
        "Atravesse o rio pelo vau"
    } else {
        "Vá até a outra margem"
    };
    m.jogo(
        json!({"Adicionar": {"elemento": {"Objetivo": {"id": "atravessar", "titulo": travessia_txt, "concluir": format!("inside('{j}', '{leste}')")}}}}),
        "Objetivo 'atravessar': chegar à outra margem",
    );
    let npc_pos = if tres_d {
        Vec3::new(0.6 * s, 1.0, -0.3 * s)
    } else {
        Vec3::new(0.55 * s, 1.0, 0.0)
    };
    let volta_pos = if tres_d {
        Vec3::new(-0.6 * s, 1.0, 0.05 * s)
    } else {
        Vec3::new(-0.6 * s, 1.0, 0.0)
    };
    match it.missao {
        Missao::Resgate | Missao::Escolta => {
            let (base, nome, titulo_m, fala) = if it.missao == Missao::Resgate {
                (
                    "aldeao_perdido",
                    "Aldeão perdido",
                    "Encontre e acalme o aldeão perdido",
                    "Você veio me buscar? A ponte caiu e a correnteza me prendeu deste lado.",
                )
            } else {
                (
                    "viajante",
                    "Viajante",
                    "Encontre o viajante que precisa de escolta",
                    "Preciso chegar à vila, mas não conheço o caminho.",
                )
            };
            let mut props = ValueMap::new();
            props.insert("vida".into(), Value::Float(100.0));
            let npc = m.marcador(
                base,
                nome,
                "personagem",
                npc_pos,
                &["npc"],
                props,
                &format!("{nome} do outro lado do rio"),
                "personagem",
            );
            let dlg = m.id(&format!("dialogo_{base}"));
            m.jogo(
                json!({"Adicionar": {"elemento": {"Dialogo": {"id": dlg, "nos": [
                    {"id": "oi", "falante": npc, "texto": fala, "opcoes": [
                        {"texto": "Siga-me, conheço o vau.", "efeitos": [
                            {"ConcluirObjetivo": {"id": "resgatar"}},
                            {"DefinirVar": {"nome": format!("{npc}_seguindo"), "valor": true}}
                        ], "proximo": "vamos"},
                        {"texto": "Espere aqui, já volto.", "proximo": "espera"}
                    ]},
                    {"id": "vamos", "falante": npc, "texto": "Obrigado! Eu sigo você.", "duracao_s": 1.0},
                    {"id": "espera", "falante": npc, "texto": "Não demore...", "duracao_s": 1.0}
                ]}}}}),
                format!("Diálogo '{dlg}' com o {nome}"),
            );
            m.jogo(
                json!({"Adicionar": {"elemento": {"Interacao": {"id": format!("falar_{npc}"), "tipo": "Falar", "rotulo": format!("Falar com {nome}"), "entidade": npc, "alcance": 2.5, "efeitos": [{"IniciarDialogo": {"id": dlg}}]}}}}),
                format!("Interação: falar com o {nome}"),
            );
            m.jogo(
                json!({"Adicionar": {"elemento": {"Objetivo": {"id": "resgatar", "titulo": titulo_m, "depende_de": ["atravessar"]}}}}),
                "Objetivo 'resgatar': concluído pela escolha no diálogo",
            );
            m.jogo(
                json!({"Adicionar": {"elemento": {"Objetivo": {
                    "id": "voltar_vila",
                    "titulo": format!("Leve {} de volta à vila", nome.to_lowercase()),
                    "depende_de": ["resgatar"],
                    "concluir": format!("inside('{j}', '{vila}')"),
                    "ao_concluir": [
                        {"Mover": {"entidade": npc, "ponto": v(volta_pos)}},
                        {"Falar": {"falante": npc, "texto": "Obrigado! Estou em casa.", "duracao_s": 1.5}}
                    ]
                }}}}),
                "Objetivo 'voltar_vila': voltar com ele à vila",
            );
        }
        Missao::Coleta => {
            m.jogo(
                json!({"Adicionar": {"elemento": {"Item": {"id": "erva", "nome": "Erva medicinal", "empilha": 10}}}}),
                "Item 'erva'",
            );
            let pontos: &[(f32, f32)] = if tres_d {
                &[(0.45, -0.45), (0.7, 0.05), (0.5, 0.4)]
            } else {
                &[(0.3, 0.0), (0.55, 0.0), (0.8, 0.0)]
            };
            for (k, (fx, fz)) in pontos.iter().enumerate() {
                let mut props = ValueMap::new();
                props.insert("item".into(), Value::Text("erva".into()));
                let pos = m.pt(fx * s, 1.0, fz * s);
                m.marcador(
                    &format!("erva{}", k + 1),
                    &format!("Erva {}", k + 1),
                    "item",
                    pos,
                    &["erva"],
                    props,
                    &format!("Erva medicinal {} na outra margem", k + 1),
                    "personagem",
                );
            }
            m.jogo(
                json!({"Adicionar": {"elemento": {"Interacao": {"id": "colher_erva", "tipo": "Pegar", "rotulo": "Colher a erva", "tag": "erva", "alcance": 1.5, "efeitos": [{"DarItem": {"item": "erva"}}, {"Remover": {"entidade": "@alvo"}}]}}}}),
                "Interação: colher ervas (etiqueta 'erva')",
            );
            m.jogo(
                json!({"Adicionar": {"elemento": {"Objetivo": {"id": "coletar", "titulo": "Colha 3 ervas medicinais", "depende_de": ["atravessar"], "concluir": format!("quantity('{j}', 'erva') >= 3")}}}}),
                "Objetivo 'coletar': 3 ervas no inventário",
            );
            m.jogo(
                json!({"Adicionar": {"elemento": {"Objetivo": {"id": "voltar_vila", "titulo": "Leve as ervas à vila", "depende_de": ["coletar"], "concluir": format!("inside('{j}', '{vila}')")}}}}),
                "Objetivo 'voltar_vila'",
            );
        }
        Missao::Exploracao => {
            let mir = m.id("mirante");
            let c = if tres_d {
                Vec3::new(0.7 * s, 1.0, 0.3 * s)
            } else {
                Vec3::new(0.7 * s, 1.0, 0.0)
            };
            m.jogo(
                json!({"Adicionar": {"elemento": {"Gatilho": {"id": mir, "nome": "Mirante", "volume": {"Esfera": {"centro": v(c), "raio": 2.0}}}}}}),
                format!("Gatilho '{mir}'"),
            );
            m.jogo(
                json!({"Adicionar": {"elemento": {"Objetivo": {"id": "mirante", "titulo": "Chegue ao mirante", "depende_de": ["atravessar"], "concluir": format!("inside('{j}', '{mir}')")}}}}),
                "Objetivo 'mirante'",
            );
        }
    }
    let limite = (100.0 + 2.0 * s).round();
    m.jogo(
        json!({"Adicionar": {"elemento": {"Vitoria": {"id": "missao_cumprida", "titulo": "Missão cumprida", "condicoes": ["objectives_done()"], "saida": {"tela": "vitoria", "musica": "vitoria"}}}}}),
        "Vitória: todos os objetivos concluídos",
    );
    let noite = if it.noite {
        "O dia nasceu e a missão falhou"
    } else {
        "A noite caiu e a missão falhou"
    };
    m.jogo(
        json!({"Adicionar": {"elemento": {"Derrota": {"id": "tempo", "titulo": noite, "condicoes": [format!("time() > {limite}")], "saida": {"tela": "derrota"}}}}}),
        format!("Derrota: tempo esgotado ({limite} s)"),
    );
    m.jogo(
        json!({"Adicionar": {"elemento": {"Derrota": {"id": "mortes", "titulo": "Morreu demais", "condicoes": ["deaths() >= 3"], "saida": {"tela": "derrota"}}}}}),
        "Derrota: 3 mortes",
    );
}

fn ambiente(m: &mut Montador, it: &Intencao, d: &Desenho) {
    if it.noite {
        let a = Ambiente {
            hora_inicial: 21.5,
            ..Ambiente::default()
        };
        m.push(
            SceneOp::DefinirAmbiente { ambiente: a },
            "Começa à noite (21h30)",
            "ambiente",
        );
    }
    if it.chuva {
        let id = m.id("nuvem");
        let area = if m.dim == Dim::D3 {
            sim_core::Vec2::new(d.s, d.s)
        } else {
            sim_core::Vec2::new(d.s, 1.0)
        };
        m.push(
            SceneOp::Fonte {
                id: Some(id),
                fonte: SourceDef::Nuvem {
                    umidade: 0.9,
                    altitude: 12.0,
                    area,
                    taxa: 6.0,
                    deriva: false,
                },
                transform: Transform::IDENTITY,
            },
            "Nuvem de chuva sobre a fase",
            "ambiente",
        );
    }
}

fn camera(m: &mut Montador, j: &str) {
    let id = m.id("cam_jogador");
    let mode = if m.dim == Dim::D3 {
        CameraMode::ThirdPerson {
            target: j.into(),
            distance: 7.0,
            height: 3.0,
            min_distance: 1.0,
            spring: 8.0,
            yaw: 0.0,
            pitch: -20.0,
        }
    } else {
        CameraMode::Fixed {
            position: Vec3::new(0.0, 6.0, 30.0),
            rotation: Quat::IDENTITY,
        }
    };
    let cam = CameraDef {
        id: id.clone(),
        name: "Jogador".into(),
        mode,
        fov_deg: 60.0,
        near: 0.05,
        far: 500.0,
    };
    m.push(
        SceneOp::Camera(CameraOp::Adicionar { camera: cam }),
        "Câmera em terceira pessoa seguindo o jogador",
        "câmera",
    );
    m.push(
        SceneOp::Camera(CameraOp::Ativar { id: Some(id) }),
        "Ativa a câmera do jogador ao abrir a fase",
        "câmera",
    );
}
