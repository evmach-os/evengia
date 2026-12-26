//! Cena (compositor): operações com autor, desfazer/refazer refletidos no mundo vivo,
//! histórico, carregar/salvar e câmeras.

use super::{ApplyResult, CameraView, Engine, EngineInfo, build_world};
use crate::error::{ApiError, ApiResult};
use crate::ext::comando_camera;
use game::GameRules;
use world::edit::{SceneEditor, apply_op};
use world::scene::EntityKind;
use world::{
    Author, CameraDef, CameraMode, CameraOp, History, InputEvent, OpOutcome, Scene, SceneOp,
};

/// O que um desfazer ou refazer mudou.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PassoDesfeito {
    /// Descrição do passo.
    pub descricao: String,
    /// Entidades afetadas.
    pub ids: Vec<String>,
    /// Arquivos do projeto trocados.
    pub arquivos: Vec<String>,
    /// Cópias de arquivos que alguém tinha mudado fora do histórico: o que estava lá não se perdeu.
    pub copias: Vec<std::path::PathBuf>,
}

impl From<OpOutcome> for PassoDesfeito {
    fn from(o: OpOutcome) -> Self {
        Self {
            descricao: o.descricao,
            ids: o.ids,
            arquivos: o.arquivos,
            copias: o.copias,
        }
    }
}

/// Autor a partir do texto (vazio = `user`).
pub fn parse_author(s: &str) -> ApiResult<Author> {
    s.trim()
        .parse::<Author>()
        .map_err(|e| ApiError::invalid(e.to_string()))
}

impl Engine {
    /// Aplica uma operação na cena autoral (com desfazer e histórico) e no mundo vivo.
    ///
    /// Se a cena autoral recusar a operação e o autor for `script`, ela é tentada só no mundo
    /// vivo (entidades criadas em jogo, que não estão na cena autoral); nesse caso não entra no
    /// desfazer e o retorno diz `so_no_mundo_vivo`. Se o mundo vivo não acompanhar uma operação
    /// aceita na cena autoral (a entidade já morreu no jogo, por exemplo), fica só o aviso no
    /// log.
    fn apply_one(&mut self, op: SceneOp, autor: Author) -> ApiResult<(Vec<String>, bool)> {
        match self.editor.apply(op.clone(), autor) {
            Ok(out) => {
                let entrada = InputEvent::scene_op(&op);
                match self.apply_input(entrada.clone()) {
                    Ok(()) => self.record_authored_edit(entrada),
                    Err(e) => tracing::warn!(
                        "'{}' valeu na cena autoral, mas o mundo vivo não acompanhou: {e}",
                        out.descricao
                    ),
                }
                tracing::info!("cena ({autor}): {}", out.descricao);
                Ok((out.ids, false))
            }
            Err(erro_autoral) => {
                if autor != Author::Script {
                    return Err(erro_autoral.into());
                }
                let mut teste = self.world.scene.clone();
                let Ok(out) = apply_op(&mut teste, &op) else {
                    return Err(erro_autoral.into());
                };
                self.apply_input(InputEvent::scene_op(&op))?;
                tracing::info!(
                    "cena ({autor}, só no mundo vivo, sem desfazer): {}",
                    out.descricao
                );
                Ok((out.ids, true))
            }
        }
    }

    /// Aplica operações de cena com autor. Com `passo_unico`, viram um passo só de desfazer
    /// (e, se uma falhar, nenhuma fica); sem ele, cada uma é um passo e as anteriores à que
    /// falhou ficam.
    pub fn apply_ops(
        &mut self,
        ops: Vec<SceneOp>,
        autor: Author,
        passo_unico: bool,
    ) -> ApiResult<ApplyResult> {
        if ops.is_empty() {
            return Err(ApiError::invalid("nenhuma operação para aplicar"));
        }
        let ops = if passo_unico && ops.len() > 1 {
            vec![SceneOp::Lote {
                ops,
                descricao: None,
            }]
        } else {
            ops
        };
        let mut r = ApplyResult::default();
        for op in ops {
            let (ids, so_vivo) = self.apply_one(op, autor)?;
            r.ids.extend(ids);
            r.so_no_mundo_vivo += so_vivo as u32;
        }
        r.tamanho_historico = self.editor.history().len() as u64;
        Ok(r)
    }

    /// Como [`Engine::apply_ops`], com as operações em JSON (`world::edit::SceneOp`).
    pub fn apply_ops_json(
        &mut self,
        jsons: &[String],
        autor: Author,
        passo_unico: bool,
    ) -> ApiResult<ApplyResult> {
        let ops = jsons
            .iter()
            .enumerate()
            .map(|(i, j)| {
                SceneOp::from_json(j)
                    .map_err(|e| ApiError::invalid(format!("operação {} ({j}): {e}", i + 1)))
            })
            .collect::<ApiResult<Vec<_>>>()?;
        self.apply_ops(ops, autor, passo_unico)
    }

    /// Operação equivalente à que o editor acabou de aplicar ao desfazer/refazer, a partir da
    /// inversa devolvida: aplicando a inversa numa cópia da cena autoral, a inversa dela é a
    /// operação feita (válida a partir do estado anterior).
    fn op_feita(&self, inversa: &SceneOp) -> ApiResult<SceneOp> {
        let mut copia = self.editor.scene().clone();
        Ok(apply_op(&mut copia, inversa)?.inversa)
    }

    /// Leva ao mundo vivo o que desfazer ou refazer mudou na cena autoral e nos arquivos.
    fn acompanhar(&mut self, out: &OpOutcome) -> ApiResult<()> {
        if out.mudou_cena() {
            let feita = InputEvent::scene_op(&self.op_feita(&out.inversa)?);
            match self.apply_input(feita.clone()) {
                Ok(()) => self.record_authored_edit(feita),
                Err(e) => tracing::warn!(
                    "'{}' valeu na cena autoral, mas o mundo vivo não acompanhou: {e}",
                    out.descricao
                ),
            }
        }
        self.arquivos_mudaram(&out.arquivos);
        Ok(())
    }

    /// Desfaz o último passo (na cena autoral, no mundo vivo e nos arquivos do projeto).
    pub fn undo(&mut self) -> ApiResult<History> {
        self.desfazer()?;
        Ok(self.editor.history().clone())
    }

    /// Como [`Engine::undo`], dizendo o que voltou e onde ficaram as cópias de arquivos que tinham
    /// mudado por fora.
    pub fn desfazer(&mut self) -> ApiResult<PassoDesfeito> {
        let out = self
            .editor
            .undo()?
            .ok_or_else(|| ApiError::precondition("nada para desfazer"))?;
        self.acompanhar(&out)?;
        tracing::info!("desfeito: {}", out.descricao);
        Ok(out.into())
    }

    /// Refaz o último passo desfeito (na cena autoral, no mundo vivo e nos arquivos).
    pub fn redo(&mut self) -> ApiResult<History> {
        self.refazer()?;
        Ok(self.editor.history().clone())
    }

    /// Como [`Engine::redo`], dizendo o que mudou (ver [`Engine::desfazer`]).
    pub fn refazer(&mut self) -> ApiResult<PassoDesfeito> {
        let out = self
            .editor
            .redo()?
            .ok_or_else(|| ApiError::precondition("nada para refazer"))?;
        self.acompanhar(&out)?;
        tracing::info!("refeito: {}", out.descricao);
        Ok(out.into())
    }

    /// Histórico de edição (com autor e se foi desfeito).
    pub fn history(&self) -> &History {
        self.editor.history()
    }

    /// Carrega uma cena (caminho relativo ao projeto) num mundo novo, com histórico novo. Com
    /// caminho vazio, refaz o mundo vivo a partir da cena autoral atual (o "parar" do editor),
    /// mantendo o histórico.
    pub fn load_scene(&mut self, caminho: &str) -> ApiResult<EngineInfo> {
        if self.gravacao.is_some() {
            return Err(ApiError::precondition(
                "gravando replay: pare a gravação antes de trocar de cena",
            ));
        }
        let caminho = caminho.trim().replace('\\', "/");
        let (cena, rel, novo_editor) = if caminho.is_empty() {
            (
                self.editor.scene().clone(),
                self.cena_caminho.clone(),
                false,
            )
        } else {
            let abs = self
                .projeto
                .resolve(&caminho)
                .map_err(|e| ApiError::denied(e.to_string()))?;
            if !abs.is_file() {
                return Err(ApiError::not_found(format!("cena '{caminho}' não existe")));
            }
            (Scene::<GameRules>::load(&abs)?, caminho, true)
        };
        let world = build_world(
            &self.projeto.raiz,
            cena.clone(),
            &rel,
            self.seed,
            self.padrao,
            self.recarga,
            self.navegacao.as_ref(),
            self.extras(),
        )?;
        self.world = world;
        if novo_editor {
            self.editor = SceneEditor::new(cena)
                .with_prefabs(self.projeto.prefab_library())
                .with_files(&self.projeto.raiz);
            self.cena_caminho = rel;
        }
        self.after_world_rebuilt();
        tracing::info!("cena carregada: {}", self.cena_caminho);
        Ok(self.info())
    }

    /// Salva a cena autoral (caminho relativo ao projeto; vazio = o arquivo atual). Salvar em
    /// outro caminho troca o arquivo atual.
    pub fn save_scene(&mut self, caminho: &str) -> ApiResult<String> {
        let rel = match caminho.trim() {
            "" => self.cena_caminho.clone(),
            c => c.replace('\\', "/"),
        };
        if !rel.ends_with(".scene.ron") {
            return Err(ApiError::invalid(format!(
                "'{rel}': a cena precisa terminar em .scene.ron"
            )));
        }
        let abs = self
            .projeto
            .resolve(&rel)
            .map_err(|e| ApiError::denied(e.to_string()))?;
        self.editor.save(&abs)?;
        self.cena_caminho = rel.clone();
        tracing::info!("cena salva: {rel}");
        Ok(rel)
    }

    /// Texto RON da cena autoral e o caminho dela.
    pub fn scene_text(&self) -> ApiResult<(String, String)> {
        Ok((
            self.cena_caminho.clone(),
            self.editor.scene().to_ron_string()?,
        ))
    }

    // -----------------------------------------------------------------------------------------
    // Câmeras
    // -----------------------------------------------------------------------------------------

    fn camera_view(&self, c: &CameraDef) -> CameraView {
        CameraView {
            id: c.id.clone(),
            nome: c.name.clone(),
            modo_json: serde_json::to_string(&c.mode).unwrap_or_default(),
            fov_deg: c.fov_deg,
            ativa: self.world.cameras.ativa.as_deref() == Some(c.id.as_str()),
        }
    }

    /// Câmeras do mundo vivo.
    pub fn cameras(&self) -> Vec<CameraView> {
        self.world
            .camera_list()
            .into_iter()
            .map(|c| self.camera_view(c))
            .collect()
    }

    /// Câmera pelo id.
    pub fn camera(&self, id: &str) -> ApiResult<CameraView> {
        self.world
            .camera(id)
            .map(|c| self.camera_view(c))
            .ok_or_else(|| ApiError::not_found(format!("câmera '{id}' não existe")))
    }

    /// Cria ou atualiza uma câmera (operação de cena `Camera`, com desfazer).
    pub fn upsert_camera(&mut self, camera: CameraDef, autor: Author) -> ApiResult<CameraView> {
        if camera.id.trim().is_empty() {
            return Err(ApiError::invalid("câmera sem id"));
        }
        let op = match self.editor.scene().entity(&camera.id).map(|e| &e.kind) {
            Some(EntityKind::Camera(_)) => CameraOp::Atualizar {
                camera: camera.clone(),
            },
            Some(outro) => {
                return Err(ApiError::invalid(format!(
                    "'{}' já existe e é {}, não câmera",
                    camera.id,
                    outro.name()
                )));
            }
            None => CameraOp::Adicionar {
                camera: camera.clone(),
            },
        };
        self.apply_ops(vec![SceneOp::Camera(op)], autor, true)?;
        self.camera(&camera.id)
    }

    /// Cria ou atualiza uma câmera a partir do JSON do modo (`world::CameraMode`). Planos
    /// próximo/distante vêm da câmera existente (ou 0,05/2000 m).
    pub fn upsert_camera_json(
        &mut self,
        id: &str,
        nome: &str,
        modo_json: &str,
        fov_deg: f32,
        autor: Author,
    ) -> ApiResult<CameraView> {
        let modo: CameraMode = serde_json::from_str(modo_json)
            .map_err(|e| ApiError::invalid(format!("modo de câmera inválido: {e}")))?;
        let base = self
            .world
            .camera(id)
            .cloned()
            .unwrap_or_else(|| CameraDef::free(id, glam::Vec3::ZERO));
        let fov = if fov_deg > 0.0 { fov_deg } else { base.fov_deg };
        if !(1.0..=179.0).contains(&fov) {
            return Err(ApiError::invalid(format!("fov {fov}° fora de 1..179")));
        }
        let camera = CameraDef {
            id: id.to_string(),
            name: if nome.trim().is_empty() {
                id.to_string()
            } else {
                nome.to_string()
            },
            mode: modo,
            fov_deg: fov,
            near: base.near,
            far: base.far,
        };
        self.upsert_camera(camera, autor)
    }

    /// Ativa uma câmera no mundo vivo (corte seco com 0, transição suave com a duração dada).
    pub fn set_active_camera(&mut self, id: &str, transicao_s: f32) -> ApiResult<CameraView> {
        if self.world.camera(id).is_none() {
            return Err(ApiError::not_found(format!("câmera '{id}' não existe")));
        }
        if !(transicao_s.is_finite() && transicao_s >= 0.0) {
            return Err(ApiError::invalid(format!(
                "transição {transicao_s} s inválida"
            )));
        }
        self.api_command(comando_camera(Some(id), transicao_s))?;
        self.camera(id)
    }
}
