//! Cola entre o gerador de mundo ([`generators::worldgen`]) e a cena autoral.
//!
//! [`plan_to_scene`] transforma um [`WorldPlan`] numa cena comum, editável no compositor:
//!
//! - **terreno**: um `Gerador` `mapa_alturas` por região (bordas iguais às das vizinhas);
//! - **água**: `Gerador` `agua` para lagos (contorno e nível) e trechos de rio (pontos e
//!   larguras), `Fonte(Nascente)` nas cabeceiras e `PinturaMaterial` nos leitos;
//! - **estradas**: `PinturaMaterial` (terra batida ou pedra) em faixa ao longo do traçado;
//! - **construções**: `Prefab` dos prefabs do projeto (`prefabs/casa.prefab.ron`, `mercado`,
//!   `acampamento`, `ponte`, `encontro_inimigos`) com os parâmetros escolhidos pelo gerador;
//! - **vegetação e rochas**: `Gerador` `arvore` e `rocha` com os parâmetros do `generators`;
//! - **assentamentos**: `Marcador` `vila`/`cidade` na praça.
//!
//! Ids: `r_<x>_<z>.<local>` (o validador reserva `/` para instâncias de prefab, então o
//! separador região/entidade é `.`). Etiquetas: `gerado`, `regiao:r_<x>_<z>`,
//! `bioma:<bioma>`, o tipo (`terreno`, `arvore`, `estrada`...) e `hash:<blake3>` do conteúdo
//! original (a própria etiqueta de hash fica de fora da conta).
//!
//! **Regra de preservação** de [`regenerate_region`] (critério 6):
//!
//! 1. Só entidades com `gerado` **e** `regiao:<a região pedida>` podem ser trocadas.
//! 2. Uma entidade gerada cujo conteúdo atual tem o mesmo hash da etiqueta `hash:` não foi
//!    editada: sai e entra a versão nova.
//! 3. Uma entidade gerada cujo conteúdo mudou (hash diferente) foi editada à mão: fica como
//!    está, e a versão nova com o mesmo id não entra (conflito informado).
//! 4. Entidades sem `gerado` (criadas à mão, ou de que o autor tirou a etiqueta) nunca mudam.
//! 5. Entidades de outras regiões e as globais (`regiao:global`) nunca mudam.
//!
//! Limitação: apagar uma entidade gerada não é lembrado; ao regenerar a região ela volta.

use crate::camera::CameraDef;
use crate::scene::{
    Ambiente, EntityKind, LightDef, Region, Scene, SceneEntity, SceneGame, SourceDef, TipoClima,
};
use crate::value::{Value, ValueMap};
use generators::GenError;
use generators::worldgen::{
    Lot, LotParam, PolylinePiece, RegionCoord, RegionPlan, SettlementKind, WorldGenParams,
    WorldPlan,
};
use glam::{Quat, Vec2, Vec3};
use serde::Serialize;
use sim_core::{Aabb, Dim, Transform};
use std::collections::BTreeSet;

/// Etiqueta das entidades criadas pelo gerador.
pub const TAG_GERADO: &str = "gerado";
/// Prefixo da etiqueta de região (`regiao:r_3_4`).
pub const PREFIXO_REGIAO: &str = "regiao:";
/// Prefixo da etiqueta de hash do conteúdo original (`hash:...`).
pub const PREFIXO_HASH: &str = "hash:";
/// Prefixo da etiqueta de bioma (`bioma:taiga`).
pub const PREFIXO_BIOMA: &str = "bioma:";
/// Região das entidades globais (câmera, sol).
pub const REGIAO_GLOBAL: &str = "global";
/// Separador entre o id da região e o id local.
pub const SEPARADOR_REGIAO: char = '.';

/// Hash do conteúdo de uma entidade (sem as etiquetas `hash:`), 16 dígitos hexadecimais.
pub fn content_hash(e: &SceneEntity) -> String {
    let mut c = e.clone();
    c.tags.retain(|t| !t.starts_with(PREFIXO_HASH));
    let texto = ron::to_string(&c).unwrap_or_else(|err| format!("erro:{err}"));
    let h = blake3::hash(texto.as_bytes());
    h.to_hex()[..16].to_string()
}

/// Hash gravado na etiqueta `hash:` (se houver).
pub fn stored_hash(e: &SceneEntity) -> Option<&str> {
    e.tags.iter().find_map(|t| t.strip_prefix(PREFIXO_HASH))
}

/// A entidade foi criada pelo gerador.
pub fn is_generated(e: &SceneEntity) -> bool {
    e.tags.iter().any(|t| t == TAG_GERADO)
}

/// A entidade foi gerada e depois editada (conteúdo difere do hash gravado).
pub fn is_edited(e: &SceneEntity) -> bool {
    is_generated(e) && stored_hash(e) != Some(content_hash(e).as_str())
}

/// Região da etiqueta `regiao:` (`None` para globais e entidades sem a etiqueta).
pub fn entity_region(e: &SceneEntity) -> Option<RegionCoord> {
    e.tags
        .iter()
        .find_map(|t| t.strip_prefix(PREFIXO_REGIAO))
        .and_then(RegionCoord::parse)
}

/// Forma canônica (ida e volta pelo RON da cena: o que salvar e carregar daria) com a
/// etiqueta de hash.
fn stamp(e: SceneEntity) -> SceneEntity {
    let mut e = ron::to_string(&e)
        .ok()
        .and_then(|t| ron::from_str::<SceneEntity>(&t).ok())
        .unwrap_or(e);
    e.tags.retain(|t| !t.starts_with(PREFIXO_HASH));
    let h = content_hash(&e);
    e.tags.push(format!("{PREFIXO_HASH}{h}"));
    e
}

fn tags(regiao: &str, bioma: Option<&str>, tipo: &str) -> Vec<String> {
    let mut t = vec![
        TAG_GERADO.to_string(),
        format!("{PREFIXO_REGIAO}{regiao}"),
        tipo.to_string(),
    ];
    if let Some(b) = bioma {
        t.push(format!("{PREFIXO_BIOMA}{b}"));
    }
    t
}

fn to_value<T: Serialize>(v: &T) -> Value {
    Value::from_serialize(v).unwrap_or_default()
}

fn round2(x: f32) -> f64 {
    (x as f64 * 100.0).round() / 100.0
}

fn lot_value(p: &LotParam) -> Value {
    match p {
        LotParam::Texto(s) => Value::Text(s.clone()),
        LotParam::Inteiro(i) => Value::Int(*i),
        LotParam::Real(r) => Value::Float(*r),
        LotParam::Bool(b) => Value::Bool(*b),
    }
}

/// Polígono (x, z) de uma faixa de largura variável ao longo de uma polilinha, relativo a
/// `origem`.
fn strip(points: &[Vec3], widths: &[f32], origem: Vec3) -> Vec<Vec2> {
    let n = points.len();
    if n < 2 {
        return Vec::new();
    }
    let p2: Vec<Vec2> = points
        .iter()
        .map(|p| Vec2::new(p.x - origem.x, p.z - origem.z))
        .collect();
    let mut left = Vec::with_capacity(n);
    let mut right = Vec::with_capacity(n);
    for i in 0..n {
        let d0 = if i > 0 {
            p2[i] - p2[i - 1]
        } else {
            p2[1] - p2[0]
        };
        let d1 = if i + 1 < n {
            p2[i + 1] - p2[i]
        } else {
            p2[n - 1] - p2[n - 2]
        };
        let dir = (d0.normalize_or_zero() + d1.normalize_or_zero()).normalize_or(Vec2::X);
        let nrm = Vec2::new(-dir.y, dir.x);
        let half = widths.get(i).copied().unwrap_or(1.0) * 0.5;
        left.push(p2[i] + nrm * half);
        right.push(p2[i] - nrm * half);
    }
    right.reverse();
    left.extend(right);
    left
}

fn y_range(points: &[Vec3], origem: Vec3, below: f32, above: f32) -> (f32, f32) {
    let (lo, hi) = points
        .iter()
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(a, b), p| {
            (a.min(p.y), b.max(p.y))
        });
    (lo - origem.y - below, hi - origem.y + above)
}

fn piece_entities(
    regiao: &str,
    tipo: &str,
    k: usize,
    piece: &PolylinePiece,
    out: &mut Vec<SceneEntity>,
) {
    let Some(&origem) = piece.pontos.first() else {
        return;
    };
    let local: Vec<Value> = piece
        .pontos
        .iter()
        .map(|p| Value::Vec3(*p - origem))
        .collect();
    let poly = strip(&piece.pontos, &piece.larguras, origem);
    if tipo == "rio" {
        let id = format!("{regiao}{SEPARADOR_REGIAO}rio_{}_{k}", piece.origem);
        let mut params = ValueMap::new();
        params.insert("tipo".into(), Value::Text("rio".into()));
        params.insert("rio".into(), Value::Int(piece.origem as i64));
        params.insert("pontos".into(), Value::List(local));
        params.insert(
            "larguras".into(),
            Value::List(
                piece
                    .larguras
                    .iter()
                    .map(|w| Value::Float(round2(*w)))
                    .collect(),
            ),
        );
        out.push(SceneEntity {
            nome: format!("Rio {} (trecho {k})", piece.origem),
            transform: Transform::from_translation(origem),
            tags: tags(regiao, None, "rio"),
            ..SceneEntity::new(
                &id,
                EntityKind::Gerador {
                    tipo: "agua".into(),
                    params: Value::Map(params),
                },
            )
        });
        let (y0, y1) = y_range(&piece.pontos, origem, 4.0, 0.5);
        out.push(SceneEntity {
            nome: format!("Leito do rio {} (trecho {k})", piece.origem),
            transform: Transform::from_translation(origem),
            tags: tags(regiao, None, "leito"),
            ..SceneEntity::new(
                &format!("{regiao}{SEPARADOR_REGIAO}leito_rio_{}_{k}", piece.origem),
                EntityKind::PinturaMaterial {
                    regiao: Region::Poligono {
                        pontos: poly,
                        y_min: y0,
                        y_max: y1,
                    },
                    material: "areia".into(),
                    apenas: None,
                },
            )
        });
    } else {
        let (y0, y1) = y_range(&piece.pontos, origem, 1.0, 1.0);
        out.push(SceneEntity {
            nome: format!("Estrada {} (trecho {k})", piece.origem),
            transform: Transform::from_translation(origem),
            tags: tags(regiao, None, "estrada"),
            ..SceneEntity::new(
                &format!("{regiao}{SEPARADOR_REGIAO}estrada_{}_{k}", piece.origem),
                EntityKind::PinturaMaterial {
                    regiao: Region::Poligono {
                        pontos: poly,
                        y_min: y0,
                        y_max: y1,
                    },
                    material: piece.material.clone(),
                    apenas: None,
                },
            )
        });
    }
}

fn lot_entity(regiao: &str, plan: &WorldPlan, l: &Lot) -> SceneEntity {
    let params: ValueMap = l
        .params
        .iter()
        .map(|(k, v)| (k.clone(), lot_value(v)))
        .collect();
    let mut t = tags(
        regiao,
        Some(l.bioma.name()),
        &format!("prefab:{}", l.prefab),
    );
    if let Some(s) = l.assentamento.and_then(|i| plan.assentamentos.get(i)) {
        t.push(format!("assentamento:{}", s.nome));
    }
    SceneEntity {
        transform: Transform {
            translation: l.pos,
            rotation: Quat::from_rotation_y(l.rot_y),
            scale: l.escala,
        },
        tags: t,
        ..SceneEntity::new(
            &format!("{regiao}{SEPARADOR_REGIAO}{}", l.id),
            EntityKind::Prefab {
                caminho: format!("prefabs/{}.prefab.ron", l.prefab),
                params,
                overrides: Default::default(),
            },
        )
    }
}

/// Entidades geradas de uma região (já canônicas e com etiqueta de hash).
pub fn region_entities(plan: &WorldPlan, r: &RegionPlan) -> Vec<SceneEntity> {
    let regiao = r.coord.id();
    let sep = SEPARADOR_REGIAO;
    let mut out = Vec::new();
    // terreno
    let mut params = ValueMap::new();
    params.insert("material".into(), Value::Text(r.material_terreno.clone()));
    params.insert("nx".into(), Value::Int(r.relevo.nx as i64));
    params.insert("nz".into(), Value::Int(r.relevo.nz as i64));
    params.insert("celula".into(), Value::Float(r.relevo.cell as f64));
    params.insert(
        "alturas".into(),
        Value::List(
            r.relevo
                .heights
                .iter()
                .map(|h| Value::Float(round2(*h)))
                .collect(),
        ),
    );
    out.push(SceneEntity {
        nome: format!("Terreno {regiao}"),
        transform: Transform::from_translation(r.relevo.origin),
        tags: tags(&regiao, Some(r.bioma_dominante.name()), "terreno"),
        ..SceneEntity::new(
            &format!("{regiao}{sep}terreno"),
            EntityKind::Gerador {
                tipo: "mapa_alturas".into(),
                params: Value::Map(params),
            },
        )
    });
    // lagos
    for &id in &r.lagos {
        let Some(l) = plan.lagos.get(id) else {
            continue;
        };
        let origem = Vec3::new(l.centro.x, l.nivel, l.centro.y);
        let contorno: Vec<Vec2> = l.contorno.iter().map(|q| *q - l.centro).collect();
        let mut params = ValueMap::new();
        params.insert("tipo".into(), Value::Text("lago".into()));
        params.insert("nivel".into(), Value::Float(round2(l.nivel)));
        params.insert("area_m2".into(), Value::Float(round2(l.area_m2)));
        params.insert(
            "profundidade_max".into(),
            Value::Float(round2(l.profundidade_max)),
        );
        params.insert(
            "contorno".into(),
            Value::List(
                contorno
                    .iter()
                    .map(|q| Value::Vec3(Vec3::new(q.x, 0.0, q.y)))
                    .collect(),
            ),
        );
        out.push(SceneEntity {
            nome: format!("Lago {id}"),
            transform: Transform::from_translation(origem),
            tags: tags(&regiao, Some("lago"), "lago"),
            ..SceneEntity::new(
                &format!("{regiao}{sep}lago_{id}"),
                EntityKind::Gerador {
                    tipo: "agua".into(),
                    params: Value::Map(params),
                },
            )
        });
        out.push(SceneEntity {
            nome: format!("Leito do lago {id}"),
            transform: Transform::from_translation(origem),
            tags: tags(&regiao, Some("lago"), "leito"),
            ..SceneEntity::new(
                &format!("{regiao}{sep}leito_lago_{id}"),
                EntityKind::PinturaMaterial {
                    regiao: Region::Poligono {
                        pontos: contorno,
                        y_min: l.fundo - l.nivel - 1.0,
                        y_max: 0.0,
                    },
                    material: "lama".into(),
                    apenas: None,
                },
            )
        });
    }
    // rios, nascentes e estradas
    for (k, p) in r.rios.iter().enumerate() {
        piece_entities(&regiao, "rio", k, p, &mut out);
    }
    for s in &r.nascentes {
        out.push(SceneEntity {
            nome: format!("Nascente do rio {}", s.rio),
            transform: Transform::from_translation(s.pos),
            tags: tags(&regiao, None, "nascente"),
            ..SceneEntity::new(
                &format!("{regiao}{sep}nascente_{}", s.rio),
                EntityKind::Fonte(SourceDef::Nascente {
                    // vazão de cabeceira que se vê vertendo (gotas de nascente de 4 L)
                    taxa: s.vazao_l_s.max(15.0),
                    material: "agua".into(),
                    velocidade: Vec3::ZERO,
                }),
            )
        });
    }
    for (k, p) in r.estradas.iter().enumerate() {
        piece_entities(&regiao, "estrada", k, p, &mut out);
    }
    // assentamentos (marcadores na praça)
    for s in &plan.assentamentos {
        if plan.grade.region_of(s.centro.x, s.centro.z) != r.coord {
            continue;
        }
        let mut props = ValueMap::new();
        props.insert("nome".into(), Value::Text(s.nome.clone()));
        props.insert("casas".into(), Value::Int(s.casas as i64));
        props.insert("material".into(), Value::Text(s.material.clone()));
        let tipo = match s.tipo {
            SettlementKind::Vila => "vila",
            SettlementKind::Cidade => "cidade",
        };
        out.push(SceneEntity {
            nome: s.nome.clone(),
            transform: Transform::from_translation(s.centro),
            tags: tags(&regiao, Some(s.bioma.name()), tipo),
            ..SceneEntity::new(
                &format!("{regiao}{sep}{}", s.nome),
                EntityKind::Marcador {
                    tipo: tipo.into(),
                    props,
                },
            )
        });
    }
    // lotes (prefabs)
    for l in &r.lotes {
        out.push(lot_entity(&regiao, plan, l));
    }
    // árvores e rochas
    for (i, a) in r.arvores.iter().enumerate() {
        out.push(SceneEntity {
            transform: Transform {
                translation: a.pos,
                rotation: Quat::from_rotation_y(a.rot_y),
                scale: Vec3::ONE,
            },
            tags: tags(&regiao, Some(a.bioma.name()), "arvore"),
            ..SceneEntity::new(
                &format!("{regiao}{sep}arvore_{i:04}"),
                EntityKind::Gerador {
                    tipo: "arvore".into(),
                    params: to_value(&a.params),
                },
            )
        });
    }
    for (i, a) in r.rochas.iter().enumerate() {
        out.push(SceneEntity {
            transform: Transform {
                translation: a.pos,
                rotation: Quat::from_rotation_y(a.rot_y),
                scale: Vec3::ONE,
            },
            tags: tags(&regiao, Some(a.bioma.name()), "rocha"),
            ..SceneEntity::new(
                &format!("{regiao}{sep}rocha_{i:04}"),
                EntityKind::Gerador {
                    tipo: "rocha".into(),
                    params: to_value(&a.params),
                },
            )
        });
    }
    out.into_iter().map(stamp).collect()
}

fn climate_kind(p: &WorldGenParams) -> TipoClima {
    let (t, u) = (p.clima.temperatura_media, p.clima.umidade);
    if t < -5.0 {
        TipoClima::Polar
    } else if u < 0.3 {
        TipoClima::Arido
    } else if t >= 22.0 && u >= 0.6 {
        TipoClima::Tropical
    } else if t < 8.0 {
        TipoClima::Frio
    } else {
        TipoClima::Temperado
    }
}

/// Monta a cena do mundo: ambiente pelo clima, limites, câmera e sol globais e as entidades de
/// todas as regiões do plano (as regiões que faltarem em `plan.regioes` são calculadas).
pub fn plan_to_scene<G: SceneGame>(plan: &WorldPlan, params: &WorldGenParams) -> Scene<G> {
    let mut cena: Scene<G> = Scene::new(&format!("Mundo {}", params.seed), Dim::D3);
    cena.seed = params.seed;
    cena.descricao = format!(
        "Mundo gerado: {} m × {} m, era {:?}, seed {}",
        params.tamanho_m, params.tamanho_m, params.era, params.seed
    );
    let mut amb = Ambiente::preset(climate_kind(params), params.clima.latitude);
    amb.temperatura_media = params.clima.temperatura_media;
    amb.umidade_base = params.clima.umidade.clamp(0.0, 1.0);
    cena.ambiente = amb;
    let st = plan.stats();
    cena.sim.bounds = Some(Aabb::new(
        Vec3::new(0.0, st.altitude.0 - 20.0, 0.0),
        Vec3::new(params.tamanho_m, st.altitude.1 + 300.0, params.tamanho_m),
    ));
    let centro = Vec3::new(params.tamanho_m * 0.5, 0.0, params.tamanho_m * 0.5);
    let cam_pos = centro + Vec3::new(0.0, st.altitude.1 + 400.0, params.tamanho_m * 0.6);
    let mut cam = CameraDef::free("camera", cam_pos);
    cam.far = params.tamanho_m * 3.0;
    let global = |id: &str, kind: EntityKind| SceneEntity {
        tags: vec![
            TAG_GERADO.into(),
            format!("{PREFIXO_REGIAO}{REGIAO_GLOBAL}"),
        ],
        ..SceneEntity::new(id, kind)
    };
    cena.entidades.push(stamp(
        global("camera", EntityKind::Camera(cam)).named("Câmera do mundo"),
    ));
    cena.entidades.push(stamp(
        global("sol", EntityKind::Luz(LightDef::default())).named("Sol"),
    ));
    cena.camera_ativa = Some("camera".into());
    for c in plan.grade.all_regions() {
        let r = match plan.region(c) {
            Some(r) => r.clone(),
            None => plan.region_plan(c),
        };
        cena.entidades.extend(region_entities(plan, &r));
    }
    cena
}

/// Resultado de [`regenerate_region`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RelatorioRegeneracao {
    /// Região.
    pub regiao: String,
    /// Entidades geradas sem edição que saíram.
    pub removidas: usize,
    /// Entidades novas que entraram.
    pub adicionadas: usize,
    /// Entidades geradas e editadas à mão que ficaram (ids).
    pub preservadas_editadas: Vec<String>,
    /// Entidades criadas à mão dentro da região (pela posição) que ficaram (ids).
    pub preservadas_manuais: Vec<String>,
    /// Entidades novas que não entraram porque o id já é de uma entidade preservada.
    pub conflitos: Vec<String>,
    /// Entidades de outras regiões (e globais) intocadas.
    pub outras_intactas: usize,
}

/// Regenera só a região `regiao` da cena a partir dos parâmetros (ver a regra de preservação
/// no topo do módulo).
pub fn regenerate_region<G: SceneGame>(
    cena: &mut Scene<G>,
    params: &WorldGenParams,
    regiao: RegionCoord,
) -> Result<RelatorioRegeneracao, GenError> {
    let plan = WorldPlan::skeleton(params)?;
    if regiao.x >= plan.grade.regioes || regiao.z >= plan.grade.regioes {
        return Err(GenError::InvalidParam(format!(
            "região {} fora do mundo",
            regiao.id()
        )));
    }
    Ok(regenerate_region_with_plan(cena, &plan, regiao))
}

/// Igual a [`regenerate_region`], com a estrutura global já calculada
/// ([`WorldPlan::skeleton`] ou [`WorldPlan::generate`]): útil para regenerar várias regiões.
pub fn regenerate_region_with_plan<G: SceneGame>(
    cena: &mut Scene<G>,
    plan: &WorldPlan,
    regiao: RegionCoord,
) -> RelatorioRegeneracao {
    let alvo = regiao.id();
    let tag_alvo = format!("{PREFIXO_REGIAO}{alvo}");
    let mut rep = RelatorioRegeneracao {
        regiao: alvo.clone(),
        ..Default::default()
    };
    let region = plan.region_plan(regiao);
    let novas = region_entities(plan, &region);

    let mut mantidas = Vec::with_capacity(cena.entidades.len());
    let mut insert_at: Option<usize> = None;
    for e in std::mem::take(&mut cena.entidades) {
        let da_regiao = e.tags.contains(&tag_alvo);
        if is_generated(&e) && da_regiao {
            if is_edited(&e) {
                rep.preservadas_editadas.push(e.id.clone());
                mantidas.push(e);
            } else {
                rep.removidas += 1;
                insert_at.get_or_insert(mantidas.len());
            }
            continue;
        }
        if !is_generated(&e) {
            let p = e.transform.translation;
            let dentro = p.x >= 0.0
                && p.z >= 0.0
                && p.x <= plan.grade.tamanho
                && p.z <= plan.grade.tamanho
                && plan.grade.region_of(p.x, p.z) == regiao;
            if dentro {
                rep.preservadas_manuais.push(e.id.clone());
            } else {
                rep.outras_intactas += 1;
            }
        } else {
            rep.outras_intactas += 1;
        }
        mantidas.push(e);
    }
    let ocupados: BTreeSet<String> = mantidas.iter().map(|e| e.id.clone()).collect();
    let mut entrar = Vec::with_capacity(novas.len());
    for e in novas {
        if ocupados.contains(&e.id) {
            rep.conflitos.push(e.id.clone());
        } else {
            entrar.push(e);
        }
    }
    rep.adicionadas = entrar.len();
    let at = insert_at.unwrap_or(mantidas.len()).min(mantidas.len());
    mantidas.splice(at..at, entrar);
    cena.entidades = mantidas;
    rep
}
