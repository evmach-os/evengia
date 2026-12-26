//! Gera a cena do projeto `exemplos/mundo-aberto`: um mundo de 16 km² (4 × 4 km) do gerador de
//! mundo (`generators::worldgen`: relevo por regiões, rios e lagos, estradas, vilas e cidades,
//! vegetação e rochas) convertido em cena autoral (`world::worldgen::plan_to_scene`), mais a
//! camada de jogo escrita à mão por cima:
//!
//! - um viajante (jogador, foco dos níveis de detalhe), personagem híbrido com animação, na praça da
//!   maior cidade, com câmera em terceira pessoa;
//! - aldeões híbridos nas praças das vilas e cidades: patrulham de dia e se recolhem à noite (regras
//!   `inimigos`, sem visão nem alvo, e `ciclo`), com o relógio do mundo acelerado (10 min de jogo por
//!   segundo);
//! - um objetivo de viagem: levar a carta até o assentamento mais distante (vitória ao chegar;
//!   derrota se passar de 30 min de jogo simulado).
//!
//! Ao abrir, a engine só constrói o que fica perto do viajante (os níveis de detalhe do projeto,
//! `configuracoes.lod` do `projeto.evengia.ron`, deixam adormecido o que fica longe e constroem
//! conforme ele chega perto). Mesmo assim a população é baixa (cada casa de peças reais tem 20 a
//! 40 mil partículas), as árvores de partículas são poucas e jovens (a mata é de cenário, por área), as rochas são poucas e a água dos rios e
//! lagos usa partículas espaçadas, para as regiões ativas e reduzidas caberem no passo.
//!
//! `cargo run -p exemplos-verif --release --example gerar_mundo_aberto -- [--contar] [seed]`
//!
//! Com `--contar`, só gera o plano e mostra quantas entidades de cada tipo a cena teria.

use generators::worldgen::{Era, WorldGenParams, WorldPlan};
use glam::Vec3;
use std::collections::BTreeMap;
use std::time::Instant;
use world::scene::colocacao::Arredores;
use world::scene::{AnimacaoDef, EntityKind, ModeloDef, PersonagemDef, Scene, SceneEntity};
use world::{CameraDef, CameraMode, Value};

/// Lê a cena de jogo do texto RON (só a seção `game`), para escrever as regras como texto.
fn regras(texto: &str) -> anyhow::Result<game::GameRules> {
    game::GameRules::from_ron_str(texto).map_err(|e| anyhow::anyhow!(e))
}

/// Moradores e a altura de cada um, m: um casal por assentamento, revezando.
const MORADORES: [(&str, f32); 4] = [
    ("aldeao", 1.75),
    ("alde", 1.62),
    ("idoso", 1.68),
    ("tecela", 1.68),
];

/// Personagem híbrido com uma das pessoas de `assets/pessoas/` (`templates/ferramentas/gente`). `clipes` troca o
/// movimento de um papel.
fn personagem(
    pessoa: &str,
    altura: f32,
    velocidade: f32,
    corrida: f32,
    clipes: &[(&str, &str)],
) -> EntityKind {
    EntityKind::Modelo(Box::new(ModeloDef {
        caminho: format!("assets/pessoas/{pessoa}.gltf"),
        personagem: Some(PersonagemDef {
            altura,
            raio: 0.3,
            velocidade,
            corrida,
            ..PersonagemDef::default()
        }),
        animacao: Some(AnimacaoDef {
            inicial: "parado".into(),
            clipes: clipes
                .iter()
                .map(|(papel, clipe)| (papel.to_string(), clipe.to_string()))
                .collect(),
            ..AnimacaoDef::default()
        }),
        ..ModeloDef::default()
    }))
}

/// A mata do mundo inteiro: contorna construções, estradas e água, e deixa livre o meio de cada vila.
fn mata(seed: u64, lado: f32, vilas: &[Vec3]) -> anyhow::Result<SceneEntity> {
    use generators::TreeSpecies::{Betula, Carvalho, Pinheiro};
    use generators::mata::{EspecieDaMata, Evitar, Livre, MataParams};
    let especie = |especie, peso, altitude, umidade, idades: [f32; 3]| EspecieDaMata {
        especie,
        peso,
        altitude,
        umidade,
        idades: idades.to_vec(),
    };
    let evitar = [
        ("estrada", 3.5),
        ("rio", 2.0),
        ("lago", 2.0),
        ("prefab:casa", 10.0),
        ("prefab:mercado", 12.0),
        ("prefab:ponte", 14.0),
        ("prefab:acampamento", 16.0),
        ("prefab:encontro_inimigos", 14.0),
        ("arvore", 4.0),
        ("rocha", 2.5),
    ];
    let p = MataParams {
        seed,
        tamanho: [lado, lado],
        densidade: 180.0,
        escala: 110.0,
        clareiras: 0.45,
        inclinacao: [21.0, 40.0],
        especies: vec![
            especie(Carvalho, 1.0, [-20.0, 170.0], 0.45, [5.0, 12.0, 16.0]),
            especie(Betula, 1.0, [-20.0, 260.0], 0.8, [4.0, 9.0, 14.0]),
            especie(Pinheiro, 1.3, [70.0, 640.0], 0.35, [5.0, 12.0, 16.0]),
        ],
        livres: vilas
            .iter()
            .enumerate()
            .map(|(k, v)| Livre {
                centro: [v.x, v.z],
                raio: if k == 0 { 38.0 } else { 28.0 },
            })
            .collect(),
        evitar: evitar
            .map(|(tag, folga)| Evitar {
                tag: tag.into(),
                folga,
            })
            .to_vec(),
        ..MataParams::default()
    };
    let kind = EntityKind::Gerador {
        tipo: world::build::MATA.into(),
        params: Value::from_serialize(&p)?,
    };
    Ok(SceneEntity::new("mata", kind)
        .named("Mata")
        .at(Vec3::new(lado * 0.5, 0.0, lado * 0.5))
        .with_tags(&["mata"]))
}

/// O que já foi posto em volta de uma praça, para achar chão livre.
struct Lugar(Arredores<game::GameRules>);

impl Lugar {
    /// Distância, m, até onde se procura.
    const BUSCA: f32 = 30.0;

    fn da_praca(
        cena: &Scene<game::GameRules>,
        raiz: &std::path::Path,
        praca: Vec3,
    ) -> anyhow::Result<Self> {
        let d = Self::BUSCA;
        let pontos = [
            praca,
            praca + Vec3::X * d,
            praca - Vec3::X * d,
            praca + Vec3::Z * d,
            praca - Vec3::Z * d,
        ];
        let mut prefabs = world::prefab::PrefabLibrary::new(Some(raiz));
        Ok(Self(Arredores::novo(
            cena,
            &mut prefabs,
            &pontos,
            Some(raiz),
            &materials::MaterialRegistry::builtin(),
        )?))
    }

    /// Volta fechada pelos pontos `volta` (relativos ao começo), no lugar mais perto de `perto` em que
    /// ela inteira passa por chão aberto, com folga para o personagem. Devolve os pontos no chão.
    fn livre(&self, perto: Vec3, volta: &[Vec3]) -> anyhow::Result<Vec<Vec3>> {
        let folgado = PersonagemDef {
            altura: 1.75,
            raio: 0.8,
            ..PersonagemDef::default()
        };
        let cabe = |x: f32, z: f32| -> Option<Vec3> {
            // nada por cima nem no caminho, também em volta do corpo
            for (dx, dz) in [(0.8, 0.0), (-0.8, 0.0), (0.0, 0.8), (0.0, -0.8)] {
                self.0.chao_livre(x + dx, z + dz)?;
            }
            let p = self.0.chao_livre(x, z)?;
            self.0.dentro_de(p, &folgado).is_none().then_some(p)
        };
        for k in 0..=(Self::BUSCA / 1.5) as u32 {
            for a in 0..if k == 0 { 1 } else { 16u32 } {
                let ang = a as f32 * std::f32::consts::TAU / 16.0;
                let base = perto + Vec3::new(ang.cos(), 0.0, ang.sin()) * 1.5 * k as f32;
                for giro in 0..8 {
                    let q = glam::Quat::from_rotation_y(giro as f32 * std::f32::consts::FRAC_PI_4);
                    let pontos: Vec<Vec3> = volta.iter().map(|v| base + q * *v).collect();
                    let passa = (0..pontos.len()).all(|i| {
                        let (p, q) = (pontos[i], pontos[(i + 1) % pontos.len()]);
                        let n = ((q - p).length() / 0.4).ceil().max(1.0) as u32;
                        (0..=n).all(|j| {
                            let x = p.lerp(q, j as f32 / n as f32);
                            cabe(x.x, x.z).is_some()
                        })
                    });
                    if passa {
                        return Ok(pontos.iter().filter_map(|p| cabe(p.x, p.z)).collect());
                    }
                }
            }
        }
        anyhow::bail!("sem chão livre a menos de {} m de {perto}", Self::BUSCA)
    }
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let contar = args.iter().any(|a| a == "--contar");
    let seed: u64 = args.iter().find_map(|a| a.parse().ok()).unwrap_or(1627);
    let params = WorldGenParams {
        seed,
        tamanho_m: 4000.0,
        resolucao: 8.0,
        tamanho_regiao_m: 500.0,
        era: Era::Medieval,
        densidade_populacao: 0.08,
        densidade_arvores: 0.02,
        densidade_rochas: 0.004,
        ..WorldGenParams::default()
    };
    let t0 = Instant::now();
    let plan = WorldPlan::generate(&params)?;
    let mut cena: Scene<game::GameRules> = world::worldgen::plan_to_scene(&plan, &params);
    println!(
        "plano de {:.0} × {:.0} m (seed {seed}) e cena em {:.2} s: {} regiões, {} entidades, {} assentamentos, {} rios, {} lagos",
        params.tamanho_m,
        params.tamanho_m,
        t0.elapsed().as_secs_f64(),
        plan.grade.all_regions().len(),
        cena.entidades.len(),
        plan.assentamentos.len(),
        plan.rios.len(),
        plan.lagos.len()
    );

    // Construções referenciadas pelo nome do prefab (`casa`, `mercado`...: `prefabs/<nome>.prefab.ron`
    // do projeto), para trocar a implementação do prefab sem reescrever a cena.
    for e in &mut cena.entidades {
        if let EntityKind::Prefab { caminho, .. } = &mut e.kind
            && let Some(nome) = caminho
                .strip_prefix("prefabs/")
                .and_then(|c| c.strip_suffix(".prefab.ron"))
        {
            *caminho = nome.to_string();
        }
    }
    // Água mais espaçada (o gerador `agua` limita a quantidade e aumenta o espaçamento sozinho).
    for e in &mut cena.entidades {
        if let EntityKind::Gerador { tipo, params } = &mut e.kind
            && tipo == "agua"
            && let Some(m) = params.as_map_mut()
        {
            m.insert("espacamento".into(), Value::Float(1.5));
            m.insert("max_particulas".into(), Value::Int(300));
        }
        if let EntityKind::Gerador { tipo, params } = &mut e.kind
            && tipo == "arvore"
            && let Some(m) = params.as_map_mut()
        {
            // Árvores jovens e de partículas grossas: a forma da espécie, com poucos milhares de
            // partículas cada.
            m.insert("idade_anos".into(), Value::Float(6.0));
            m.insert("espacamento".into(), Value::Float(0.2));
            m.insert("folhas_por_ponta".into(), Value::Int(1));
        }
    }

    let mut por_tipo: BTreeMap<String, usize> = BTreeMap::new();
    for e in &cena.entidades {
        let k = match &e.kind {
            EntityKind::Gerador { tipo, .. } => format!("gerador:{tipo}"),
            EntityKind::Prefab { caminho, .. } => format!("prefab:{caminho}"),
            outro => outro.name().to_string(),
        };
        *por_tipo.entry(k).or_insert(0) += 1;
    }
    for (k, n) in &por_tipo {
        println!("  {k:<44} {n}");
    }
    if contar {
        return Ok(());
    }

    // ------------------------------------------------------------------ camada de jogo
    let cidade = plan
        .assentamentos
        .iter()
        .max_by_key(|s| (s.casas, s.nome.clone()))
        .ok_or_else(|| anyhow::anyhow!("o mundo gerado não tem assentamentos"))?;
    let praca = cidade.centro;
    println!(
        "viajante na praça de {} ({} casas) em ({:.0}, {:.1}, {:.0})",
        cidade.nome, cidade.casas, praca.x, praca.y, praca.z
    );
    cena.nome = "Mundo aberto (16 km²)".into();
    cena.descricao = format!(
        "Mundo gerado pelo worldgen (seed {seed}, 4 × 4 km, era medieval) com streaming de regiões e aldeões com rotina."
    );
    cena.ambiente.aceleracao_tempo = 600.0;
    // Clima em células de 250 m (16 × 16 no mundo todo), atualizado a cada 5 s.
    cena.ambiente.grade_clima.celula = 250.0;
    cena.ambiente.grade_clima.passo = 5.0;
    cena.ambiente.hora_inicial = 7.0;
    cena.sim.substeps = 4;
    cena.sim.iterations = 1;

    let mut vilas: Vec<Vec3> = plan.assentamentos.iter().map(|s| s.centro).collect();
    vilas.sort_by(|a, b| a.distance(praca).total_cmp(&b.distance(praca)));
    cena.entidades.push(mata(seed, params.tamanho_m, &vilas)?);

    let raiz = exemplos_verif::pasta_exemplos().join("mundo-aberto");
    let inicio = Lugar::da_praca(&cena, &raiz, praca)?.livre(praca, &[Vec3::ZERO])?[0];
    let viajante = SceneEntity::new(
        "viajante",
        personagem("visitante", 1.75, 6.0, 14.0, &[("andar", "correr")]),
    )
    .named("Viajante")
    .at(inicio + Vec3::new(0.0, 0.1, 0.0))
    .with_tags(&["jogador"]);
    cena.entidades.push(viajante);

    // Aldeões: dois por assentamento (até 12), na praça, com uma volta curta de patrulha.
    let mut aldeoes: Vec<(String, Vec<Vec3>)> = Vec::new();
    for (i, s) in plan.assentamentos.iter().enumerate().take(6) {
        let lugar = Lugar::da_praca(&cena, &raiz, s.centro)?;
        for k in 0..2u32 {
            let id = format!("aldeao_{i}_{k}");
            let (pessoa, altura) = MORADORES[(2 * i + k as usize) % MORADORES.len()];
            let volta = lugar.livre(
                s.centro + Vec3::new(3.0 + 2.0 * k as f32, 0.0, 2.0),
                &[
                    Vec3::ZERO,
                    Vec3::new(8.0, 0.0, 4.0),
                    Vec3::new(2.0, 0.0, 9.0),
                ],
            )?;
            let ent = SceneEntity::new(&id, personagem(pessoa, altura, 1.6, 3.5, &[]))
                .named(&format!("Aldeão de {}", s.nome))
                // com `no_chao` a altura é a folga sobre o chão
                .at(volta[0].with_y(0.0))
                .with_tags(&["no_chao", "aldeao"]);
            cena.entidades.push(ent);
            aldeoes.push((id, volta));
        }
    }

    // Câmeras: terceira pessoa no viajante (ativa) e a câmera alta do gerador.
    cena.entidades.push(
        SceneEntity::new(
            "cam_viajante",
            EntityKind::Camera(CameraDef {
                id: "cam_viajante".into(),
                name: "Viajante".into(),
                mode: CameraMode::ThirdPerson {
                    target: "viajante".into(),
                    distance: 12.0,
                    height: 5.0,
                    min_distance: 2.0,
                    spring: 4.0,
                    yaw: 0.0,
                    pitch: -20.0,
                },
                fov_deg: 60.0,
                near: 0.1,
                far: 6000.0,
            }),
        )
        .named("Segue o viajante"),
    );
    cena.camera_ativa = Some("cam_viajante".into());

    // Destino da viagem: o assentamento mais longe da praça de partida.
    let (destino_id, destino_nome) = cena
        .entidades
        .iter()
        .filter(|e| matches!(&e.kind, EntityKind::Marcador { tipo, .. } if tipo == "vila" || tipo == "cidade"))
        .max_by(|a, b| {
            a.transform
                .translation
                .distance(praca)
                .total_cmp(&b.transform.translation.distance(praca))
        })
        .map(|e| (e.id.clone(), e.nome.clone()))
        .ok_or_else(|| anyhow::anyhow!("sem marcadores de assentamento"))?;
    println!("destino da viagem: {destino_nome} ({destino_id})");

    // Rotina dos aldeões: de dia andam pela praça; à noite se recolhem.
    let patrulhas: Vec<String> = aldeoes
        .iter()
        .map(|(id, volta)| {
            let pontos: Vec<String> = volta
                .iter()
                .map(|p| format!("({:.2}, {:.2}, {:.2})", p.x, p.y, p.z))
                .collect();
            format!(
                "(id: \"rotina_{id}\", entidade: Some(\"{id}\"), patrulha: [{}], espera_s: 4.0, visao: 0.0, audicao: 0.0, velocidade_patrulha: 1.0, alvo: \"ninguem\")",
                pontos.join(", ")
            )
        })
        .collect();
    let todos = |efeito: &str| -> String {
        aldeoes
            .iter()
            .map(|(id, _)| format!("{efeito}(entidade: \"{id}\")"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let texto = format!(
        r#"(
    jogador: Some("viajante"),
    objetivos: [
        (
            id: "viagem",
            titulo: "Leve a carta até {destino_nome}",
            descricao: "A vila mais distante do mapa; siga as estradas ou corte pelos campos.",
            concluir: Some("distance('viajante', '{destino_id}') < 40"),
        ),
    ],
    vitoria: [(id: "carta_entregue", titulo: "Carta entregue em {destino_nome}", condicoes: ["objectives_done()"])],
    derrota: [(id: "atraso", titulo: "A carta chegou tarde demais", condicoes: ["time() > 1800"])],
    inimigos: [{patrulhas}],
    ciclo: (amanhecer: 6.0, anoitecer: 19.0, ao_amanhecer: [{mostrar}], ao_anoitecer: [{esconder}]),
)"#,
        patrulhas = patrulhas.join(", "),
        mostrar = todos("Mostrar"),
        esconder = todos("Esconder"),
    );
    cena.game = regras(&texto)?;

    let arquivo = raiz.join("cenas/mundo.scene.ron");
    std::fs::create_dir_all(arquivo.parent().unwrap_or(&raiz))?;
    cena.save(&arquivo)?;
    let tamanho = std::fs::metadata(&arquivo)?.len();
    println!(
        "cena gravada: {} ({:.1} MB, {} entidades)",
        arquivo.display(),
        tamanho as f64 / 1.0e6,
        cena.entidades.len()
    );
    Ok(())
}
