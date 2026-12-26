//! Operações de cena (compositor): cada uma devolve a operação inversa.

use crate::camera::{CameraDef, CameraMode, OrbitCenter, RailLook};
use crate::error::{WorldError, WorldResult};
use crate::scene::{
    Ambiente, EntityKind, ID_SEPARATOR, Region, Scene, SceneEntity, SceneGame, SourceDef,
};
use crate::value::{Value, ValueMap};
use serde::{Deserialize, Serialize};
use sim_core::Transform;

/// Operação sobre câmeras.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum CameraOp {
    /// Cria uma câmera (entidade `Camera` com o id da câmera).
    Adicionar {
        /// Câmera.
        camera: CameraDef,
    },
    /// Troca a definição de uma câmera existente (pelo id).
    Atualizar {
        /// Câmera.
        camera: CameraDef,
    },
    /// Apaga uma câmera.
    Remover {
        /// Id.
        id: String,
    },
    /// Define a câmera ativa ao abrir a cena (`None` = nenhuma).
    Ativar {
        /// Id.
        #[serde(default)]
        id: Option<String>,
    },
}

/// Operação do compositor. Viaja em JSON pela `api` (`ApplyOps`); toda operação tem inversa e
/// entra no desfazer com o autor.
///
/// ```json
/// {"ColocarPrefab": {"id": "casa1", "caminho": "prefabs/casa.prefab.ron", "params": {"material": "pedra"}}}
/// {"Transformar": {"id": "casa1", "transform": {"translation": [4, 0, 2]}}}
/// {"DefinirPropriedade": {"id": "rocha", "caminho": "kind.params.raio", "valor": 1.5}}
/// {"Camera": {"Ativar": {"id": "cam_principal"}}}
/// ```
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum SceneOp {
    /// Acrescenta uma entidade (no fim ou na posição dada).
    AdicionarEntidade {
        /// Entidade.
        entidade: SceneEntity,
        /// Posição na lista.
        #[serde(default)]
        indice: Option<usize>,
    },
    /// Apaga uma entidade.
    RemoverEntidade {
        /// Id.
        id: String,
    },
    /// Posiciona, gira e escala.
    Transformar {
        /// Id.
        id: String,
        /// Transformação nova.
        transform: Transform,
    },
    /// Define (ou apaga, sem valor) uma propriedade por caminho. Sem `id`, vale para a cena
    /// (`nome`, `seed`, `sim.dt`, `ambiente.hora_inicial`, `variaveis.ouro`...).
    DefinirPropriedade {
        /// Entidade (ausente = a cena).
        #[serde(default)]
        id: Option<String>,
        /// Caminho (`kind.params.altura`, `transform.translation.y`, `nome`).
        caminho: String,
        /// Valor (ausente = apagar).
        #[serde(default)]
        valor: Option<Value>,
    },
    /// Coloca um prefab.
    #[serde(alias = "PlacePrefab")]
    ColocarPrefab {
        /// Id da instância (ausente = gerado a partir do nome do prefab).
        #[serde(default)]
        id: Option<String>,
        /// Caminho ou nome do prefab.
        #[serde(alias = "prefab")]
        caminho: String,
        /// Parâmetros.
        #[serde(default)]
        params: ValueMap,
        /// Onde.
        #[serde(default)]
        transform: Transform,
        /// Nome para exibir.
        #[serde(default)]
        nome: String,
    },
    /// Pinta um material numa região.
    PintarMaterial {
        /// Id da pintura (ausente = gerado).
        #[serde(default)]
        id: Option<String>,
        /// Região (local à transformação).
        regiao: Region,
        /// Material.
        material: String,
        /// Só sobre este material.
        #[serde(default)]
        apenas: Option<String>,
        /// Posição da região.
        #[serde(default)]
        transform: Transform,
    },
    /// Troca o ambiente inteiro (hora, estação, clima, vento).
    DefinirAmbiente {
        /// Ambiente novo.
        ambiente: Ambiente,
    },
    /// Câmeras.
    Camera(CameraOp),
    /// Cria ou atualiza uma fonte de clima (nuvem, nascente, vento, ignição, temperatura).
    Fonte {
        /// Id (ausente = nova fonte com id gerado; existente = atualiza).
        #[serde(default)]
        id: Option<String>,
        /// Definição.
        fonte: SourceDef,
        /// Onde.
        #[serde(default)]
        transform: Transform,
    },
    /// Operação de regras de jogo (JSON do crate `game`, repassada a `SceneGame::apply_op`).
    Jogo(serde_json::Value),
    /// Troca o nome para exibir e/ou o id (as referências de câmera acompanham).
    Renomear {
        /// Id atual.
        id: String,
        /// Nome novo.
        #[serde(default)]
        nome: Option<String>,
        /// Id novo.
        #[serde(default)]
        novo_id: Option<String>,
    },
    /// Várias operações como uma só (desfaz tudo junto; se uma falha, nenhuma fica).
    Lote {
        /// Operações, em ordem.
        ops: Vec<SceneOp>,
        /// Descrição para o histórico.
        #[serde(default)]
        descricao: Option<String>,
    },
}

impl SceneOp {
    /// Lê de JSON (como vem da `api`).
    pub fn from_json(json: &str) -> WorldResult<Self> {
        serde_json::from_str(json)
            .map_err(|e| WorldError::Edicao(format!("operação JSON inválida: {e}")))
    }

    /// Escreve em JSON.
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    /// Descrição para o histórico.
    pub fn describe(&self) -> String {
        match self {
            SceneOp::AdicionarEntidade { entidade, .. } => {
                format!("Adicionar {} '{}'", entidade.kind_name(), entidade.id)
            }
            SceneOp::RemoverEntidade { id } => format!("Remover '{id}'"),
            SceneOp::Transformar { id, .. } => format!("Transformar '{id}'"),
            SceneOp::DefinirPropriedade { id, caminho, .. } => match id {
                Some(id) => format!("Definir '{caminho}' de '{id}'"),
                None => format!("Definir '{caminho}' da cena"),
            },
            SceneOp::ColocarPrefab { caminho, id, .. } => match id {
                Some(id) => format!("Colocar prefab '{caminho}' como '{id}'"),
                None => format!("Colocar prefab '{caminho}'"),
            },
            SceneOp::PintarMaterial { material, .. } => format!("Pintar '{material}'"),
            SceneOp::DefinirAmbiente { .. } => "Definir ambiente".into(),
            SceneOp::Camera(c) => match c {
                CameraOp::Adicionar { camera } => format!("Adicionar câmera '{}'", camera.id),
                CameraOp::Atualizar { camera } => format!("Atualizar câmera '{}'", camera.id),
                CameraOp::Remover { id } => format!("Remover câmera '{id}'"),
                CameraOp::Ativar { id } => {
                    format!("Ativar câmera '{}'", id.as_deref().unwrap_or("nenhuma"))
                }
            },
            SceneOp::Fonte { id, fonte, .. } => match id {
                Some(id) => format!("Fonte {} '{id}'", fonte.name()),
                None => format!("Nova fonte {}", fonte.name()),
            },
            SceneOp::Jogo(_) => "Regras de jogo".into(),
            SceneOp::Renomear { id, novo_id, nome } => match (novo_id, nome) {
                (Some(n), _) => format!("Renomear id '{id}' → '{n}'"),
                (None, Some(n)) => format!("Renomear '{id}' para \"{n}\""),
                _ => format!("Renomear '{id}'"),
            },
            SceneOp::Lote { ops, descricao } => descricao
                .clone()
                .unwrap_or_else(|| format!("Lote de {} operações", ops.len())),
        }
    }
}

/// Resultado de aplicar uma operação.
#[derive(Clone, Debug, PartialEq)]
pub struct OpOutcome {
    /// Operação que desfaz esta.
    pub inversa: SceneOp,
    /// Ids de entidade criados ou alterados, em ordem.
    pub ids: Vec<String>,
    /// Descrição para o histórico.
    pub descricao: String,
    /// Mudou algo do nível da cena (ambiente, simulação, câmera ativa, variáveis).
    pub nivel_cena: bool,
    /// Mudou a seção de jogo.
    pub jogo: bool,
    /// Arquivos do projeto trocados (desfazer e refazer de passos com arquivos).
    pub arquivos: Vec<String>,
    /// Cópias de arquivos que tinham mudado fora do histórico e foram trocados mesmo assim.
    pub copias: Vec<std::path::PathBuf>,
}

impl OpOutcome {
    /// Mexeu na cena (e não só em arquivos).
    pub fn mudou_cena(&self) -> bool {
        !matches!(&self.inversa, SceneOp::Lote { ops, .. } if ops.is_empty())
    }
}

fn check_new_id<G: SceneGame>(cena: &Scene<G>, id: &str) -> WorldResult<()> {
    if id.trim().is_empty() {
        return Err(WorldError::Edicao("id vazio".into()));
    }
    if id.contains(ID_SEPARATOR) {
        return Err(WorldError::Edicao(format!(
            "id '{id}' não pode conter '{ID_SEPARATOR}'"
        )));
    }
    if cena.entity(id).is_some() {
        return Err(WorldError::Edicao(format!("já existe uma entidade '{id}'")));
    }
    Ok(())
}

fn base_name(caminho: &str) -> String {
    let nome = caminho.rsplit(['/', '\\']).next().unwrap_or(caminho);
    let nome = nome.strip_suffix(".prefab.ron").unwrap_or(nome);
    let limpo: String = nome
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if limpo.is_empty() {
        "entidade".into()
    } else {
        limpo
    }
}

fn not_found(id: &str) -> WorldError {
    WorldError::Edicao(format!("entidade '{id}' não existe"))
}

fn rename_camera_refs(c: &mut CameraDef, de: &str, para: &str) {
    let troca = |s: &mut String| {
        if s == de {
            *s = para.to_string();
        }
    };
    match &mut c.mode {
        CameraMode::Head { entity } => troca(entity),
        CameraMode::ThirdPerson { target, .. }
        | CameraMode::FixedLookAt { target, .. }
        | CameraMode::Side2D { target, .. }
        | CameraMode::Top2D { target, .. } => troca(target),
        CameraMode::Orbit {
            center: OrbitCenter::Entity(e),
            ..
        } => troca(e),
        CameraMode::Rail {
            look: RailLook::Entity(e),
            ..
        } => troca(e),
        _ => {}
    }
}

fn outcome(inversa: SceneOp, ids: Vec<String>, descricao: String) -> OpOutcome {
    OpOutcome {
        inversa,
        ids,
        descricao,
        nivel_cena: false,
        jogo: false,
        arquivos: Vec::new(),
        copias: Vec::new(),
    }
}

/// Aplica uma operação na cena e devolve a inversa. Em erro, a cena fica como estava.
pub fn apply_op<G: SceneGame>(cena: &mut Scene<G>, op: &SceneOp) -> WorldResult<OpOutcome> {
    let descricao = op.describe();
    match op {
        SceneOp::AdicionarEntidade { entidade, indice } => {
            check_new_id(cena, &entidade.id)?;
            let mut e = entidade.clone();
            if let EntityKind::Camera(c) = &mut e.kind {
                c.id = e.id.clone();
            }
            let i = indice
                .unwrap_or(cena.entidades.len())
                .min(cena.entidades.len());
            let id = e.id.clone();
            cena.entidades.insert(i, e);
            Ok(outcome(
                SceneOp::RemoverEntidade { id: id.clone() },
                vec![id],
                descricao,
            ))
        }
        SceneOp::RemoverEntidade { id } => {
            let i = cena.entity_index(id).ok_or_else(|| not_found(id))?;
            let e = cena.entidades.remove(i);
            let readd = SceneOp::AdicionarEntidade {
                entidade: e,
                indice: Some(i),
            };
            let mut out = if cena.camera_ativa.as_deref() == Some(id.as_str()) {
                cena.camera_ativa = None;
                let mut o = outcome(
                    SceneOp::Lote {
                        ops: vec![
                            readd,
                            SceneOp::Camera(CameraOp::Ativar {
                                id: Some(id.clone()),
                            }),
                        ],
                        descricao: None,
                    },
                    vec![id.clone()],
                    descricao,
                );
                o.nivel_cena = true;
                o
            } else {
                outcome(readd, vec![id.clone()], descricao)
            };
            out.ids = vec![id.clone()];
            Ok(out)
        }
        SceneOp::Transformar { id, transform } => {
            let e = cena.entity_mut(id).ok_or_else(|| not_found(id))?;
            let antes = std::mem::replace(&mut e.transform, *transform);
            Ok(outcome(
                SceneOp::Transformar {
                    id: id.clone(),
                    transform: antes,
                },
                vec![id.clone()],
                descricao,
            ))
        }
        SceneOp::DefinirPropriedade {
            id: Some(id),
            caminho,
            valor,
        } => {
            let e = cena.entity_mut(id).ok_or_else(|| not_found(id))?;
            let mut novo = e.clone();
            let antes = novo
                .set_property(caminho, valor.clone())
                .map_err(WorldError::Edicao)?;
            if novo.id != *id {
                return Err(WorldError::Edicao(
                    "para trocar o id use a operação Renomear".into(),
                ));
            }
            if let EntityKind::Camera(c) = &mut novo.kind {
                c.id = novo.id.clone();
            }
            *e = novo;
            Ok(outcome(
                SceneOp::DefinirPropriedade {
                    id: Some(id.clone()),
                    caminho: caminho.clone(),
                    valor: antes,
                },
                vec![id.clone()],
                descricao,
            ))
        }
        SceneOp::DefinirPropriedade {
            id: None,
            caminho,
            valor,
        } => {
            let raiz = caminho.split('.').next().unwrap_or_default();
            if matches!(raiz, "entidades" | "game" | "version" | "referencias") {
                return Err(WorldError::Edicao(format!(
                    "'{raiz}' não se altera por caminho (use as operações de entidade, de jogo ou edite o arquivo)"
                )));
            }
            let mut v = Value::from_serialize(&*cena)?;
            let antes = v.set_path(caminho, valor.clone())?;
            let mut nova: Scene<G> = v.deserialize_into().map_err(|e| {
                WorldError::Edicao(format!("propriedade '{caminho}' da cena inválida: {e}"))
            })?;
            nova.entidades = std::mem::take(&mut cena.entidades);
            nova.referencias = std::mem::take(&mut cena.referencias);
            nova.game = std::mem::take(&mut cena.game);
            *cena = nova;
            let mut o = outcome(
                SceneOp::DefinirPropriedade {
                    id: None,
                    caminho: caminho.clone(),
                    valor: antes,
                },
                Vec::new(),
                descricao,
            );
            o.nivel_cena = true;
            Ok(o)
        }
        SceneOp::ColocarPrefab {
            id,
            caminho,
            params,
            transform,
            nome,
        } => {
            let id = id
                .clone()
                .unwrap_or_else(|| cena.unique_id(&base_name(caminho)));
            check_new_id(cena, &id)?;
            let mut e = SceneEntity::new(
                &id,
                EntityKind::Prefab {
                    caminho: caminho.clone(),
                    params: params.clone(),
                    overrides: Default::default(),
                },
            )
            .with_transform(*transform);
            e.nome = nome.clone();
            cena.entidades.push(e);
            Ok(outcome(
                SceneOp::RemoverEntidade { id: id.clone() },
                vec![id],
                descricao,
            ))
        }
        SceneOp::PintarMaterial {
            id,
            regiao,
            material,
            apenas,
            transform,
        } => {
            let id = id.clone().unwrap_or_else(|| cena.unique_id("pintura"));
            check_new_id(cena, &id)?;
            let e = SceneEntity::new(
                &id,
                EntityKind::PinturaMaterial {
                    regiao: regiao.clone(),
                    material: material.clone(),
                    apenas: apenas.clone(),
                },
            )
            .with_transform(*transform);
            cena.entidades.push(e);
            Ok(outcome(
                SceneOp::RemoverEntidade { id: id.clone() },
                vec![id],
                descricao,
            ))
        }
        SceneOp::DefinirAmbiente { ambiente } => {
            let antes = std::mem::replace(&mut cena.ambiente, ambiente.clone());
            let mut o = outcome(
                SceneOp::DefinirAmbiente { ambiente: antes },
                Vec::new(),
                descricao,
            );
            o.nivel_cena = true;
            Ok(o)
        }
        SceneOp::Camera(c) => apply_camera_op(cena, c, descricao),
        SceneOp::Fonte {
            id,
            fonte,
            transform,
        } => {
            if let Some(id) = id
                && let Some(e) = cena.entity_mut(id)
            {
                let EntityKind::Fonte(velha) = &e.kind else {
                    return Err(WorldError::Edicao(format!(
                        "'{id}' não é uma fonte ({})",
                        e.kind_name()
                    )));
                };
                let velha = velha.clone();
                let t_velho = e.transform;
                e.kind = EntityKind::Fonte(fonte.clone());
                e.transform = *transform;
                return Ok(outcome(
                    SceneOp::Fonte {
                        id: Some(id.clone()),
                        fonte: velha,
                        transform: t_velho,
                    },
                    vec![id.clone()],
                    descricao,
                ));
            }
            let id = id
                .clone()
                .unwrap_or_else(|| cena.unique_id(&format!("fonte_{}", fonte.name())));
            check_new_id(cena, &id)?;
            let e =
                SceneEntity::new(&id, EntityKind::Fonte(fonte.clone())).with_transform(*transform);
            cena.entidades.push(e);
            Ok(outcome(
                SceneOp::RemoverEntidade { id: id.clone() },
                vec![id],
                descricao,
            ))
        }
        SceneOp::Jogo(json) => {
            let inversa = cena.game.apply_op(json).map_err(WorldError::Edicao)?;
            let mut o = outcome(SceneOp::Jogo(inversa), Vec::new(), descricao);
            o.jogo = true;
            Ok(o)
        }
        SceneOp::Renomear { id, nome, novo_id } => {
            let i = cena.entity_index(id).ok_or_else(|| not_found(id))?;
            if let Some(n) = novo_id
                && n != id
            {
                check_new_id(cena, n)?;
            }
            let nome_antigo = cena.entidades[i].nome.clone();
            if let Some(n) = nome {
                cena.entidades[i].nome = n.clone();
            }
            let mut ids = vec![id.clone()];
            let mut nivel = false;
            let id_final = match novo_id {
                Some(n) if n != id => {
                    cena.entidades[i].id = n.clone();
                    if let EntityKind::Camera(c) = &mut cena.entidades[i].kind {
                        c.id = n.clone();
                    }
                    for e in &mut cena.entidades {
                        if let EntityKind::Camera(c) = &mut e.kind {
                            rename_camera_refs(c, id, n);
                        }
                    }
                    if cena.camera_ativa.as_deref() == Some(id.as_str()) {
                        cena.camera_ativa = Some(n.clone());
                        nivel = true;
                    }
                    ids.push(n.clone());
                    n.clone()
                }
                _ => id.clone(),
            };
            let mut o = outcome(
                SceneOp::Renomear {
                    id: id_final.clone(),
                    nome: nome.as_ref().map(|_| nome_antigo),
                    novo_id: (id_final != *id).then(|| id.clone()),
                },
                ids,
                descricao,
            );
            o.nivel_cena = nivel;
            Ok(o)
        }
        SceneOp::Lote { ops, descricao: d } => {
            let mut inversas: Vec<SceneOp> = Vec::new();
            let mut ids = Vec::new();
            let (mut nivel, mut jogo) = (false, false);
            for (k, sub) in ops.iter().enumerate() {
                match apply_op(cena, sub) {
                    Ok(o) => {
                        inversas.push(o.inversa);
                        ids.extend(o.ids);
                        nivel |= o.nivel_cena;
                        jogo |= o.jogo;
                    }
                    Err(e) => {
                        for inv in inversas.iter().rev() {
                            let _ = apply_op(cena, inv);
                        }
                        return Err(WorldError::Edicao(format!(
                            "operação {} do lote falhou: {e}",
                            k + 1
                        )));
                    }
                }
            }
            inversas.reverse();
            Ok(OpOutcome {
                inversa: SceneOp::Lote {
                    ops: inversas,
                    descricao: d.clone(),
                },
                ids,
                descricao,
                nivel_cena: nivel,
                jogo,
                arquivos: Vec::new(),
                copias: Vec::new(),
            })
        }
    }
}

fn apply_camera_op<G: SceneGame>(
    cena: &mut Scene<G>,
    op: &CameraOp,
    descricao: String,
) -> WorldResult<OpOutcome> {
    match op {
        CameraOp::Adicionar { camera } => {
            check_new_id(cena, &camera.id)?;
            let mut e = SceneEntity::new(&camera.id, EntityKind::Camera(camera.clone()));
            e.nome = camera.name.clone();
            cena.entidades.push(e);
            Ok(outcome(
                SceneOp::Camera(CameraOp::Remover {
                    id: camera.id.clone(),
                }),
                vec![camera.id.clone()],
                descricao,
            ))
        }
        CameraOp::Atualizar { camera } => {
            let e = cena
                .entity_mut(&camera.id)
                .ok_or_else(|| not_found(&camera.id))?;
            let EntityKind::Camera(velha) = &mut e.kind else {
                return Err(WorldError::Edicao(format!(
                    "'{}' não é uma câmera",
                    camera.id
                )));
            };
            let antes = std::mem::replace(velha, camera.clone());
            Ok(outcome(
                SceneOp::Camera(CameraOp::Atualizar { camera: antes }),
                vec![camera.id.clone()],
                descricao,
            ))
        }
        CameraOp::Remover { id } => {
            let e = cena.entity(id).ok_or_else(|| not_found(id))?;
            if !matches!(e.kind, EntityKind::Camera(_)) {
                return Err(WorldError::Edicao(format!("'{id}' não é uma câmera")));
            }
            let mut o = apply_op(cena, &SceneOp::RemoverEntidade { id: id.clone() })?;
            o.descricao = descricao;
            Ok(o)
        }
        CameraOp::Ativar { id } => {
            if let Some(id) = id {
                let e = cena.entity(id).ok_or_else(|| not_found(id))?;
                if !matches!(e.kind, EntityKind::Camera(_)) {
                    return Err(WorldError::Edicao(format!("'{id}' não é uma câmera")));
                }
            }
            let antes = std::mem::replace(&mut cena.camera_ativa, id.clone());
            let mut o = outcome(
                SceneOp::Camera(CameraOp::Ativar { id: antes }),
                id.iter().cloned().collect(),
                descricao,
            );
            o.nivel_cena = true;
            Ok(o)
        }
    }
}
