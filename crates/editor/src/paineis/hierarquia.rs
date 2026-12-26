//! Hierarquia da cena: entidades por categoria (com os filhos dos prefabs expandidos e as
//! entidades criadas em jogo), filtro, seleção, renomear, duplicar, remover e o menu de
//! adicionar entidade por tipo (geradores, corpo, SDF, asset e prefab do projeto, câmera, fonte,
//! marcador, luz).

use crate::app::EditorApp;
use crate::camera_editor::FonteVista;
use crate::comandos::Comando;
use crate::ecs::{Categoria, NoCena};
use crate::roteiro::TipoNovo;
use game::GameRules;
use glam::{Vec2, Vec3};
use sim_core::Transform;
use world::scene::{
    EntityKind, FisicaDef, LightKind, ModeloDef, PersonagemDef, SpriteDef, TipoCorpo, VeiculoDef,
};
use world::{CameraDef, LightDef, Scene, SceneEntity, SceneOp, SourceDef, TemperatureCurve, Value};

fn semente(id: &str) -> i64 {
    id.bytes()
        .fold(7i64, |h, b| h.wrapping_mul(31).wrapping_add(b as i64))
        .rem_euclid(10_000)
}

/// Operação que acrescenta uma entidade nova do tipo dado (id único a partir da base), na
/// posição dada. Câmeras usam a definição passada (a pose do viewport).
pub fn nova_entidade(
    cena: &Scene<GameRules>,
    tipo: TipoNovo,
    id: Option<&str>,
    pos: Vec3,
    camera: Option<CameraDef>,
) -> (SceneOp, String) {
    let base = match tipo {
        TipoNovo::Terreno => "terreno",
        TipoNovo::Arvore => "arvore",
        TipoNovo::Rocha => "rocha",
        TipoNovo::Bloco => "bloco",
        TipoNovo::Corpo => "corpo",
        TipoNovo::Sdf => "forma",
        TipoNovo::Camera => "camera",
        TipoNovo::Nuvem => "nuvem",
        TipoNovo::Nascente => "nascente",
        TipoNovo::Vento => "vento",
        TipoNovo::Ignicao => "ignicao",
        TipoNovo::Temperatura => "temperatura",
        TipoNovo::Marcador => "marcador",
        TipoNovo::Luz => "luz",
        TipoNovo::Modelo => "modelo",
        TipoNovo::Personagem => "personagem",
        TipoNovo::Veiculo => "veiculo",
        TipoNovo::Sprite => "sprite",
        TipoNovo::Emissor => "emissor",
    };
    let id = match id {
        Some(i) if cena.entity(i).is_none() => i.to_string(),
        Some(i) => cena.unique_id(i),
        None => cena.unique_id(base),
    };
    let s = semente(&id);
    let gerador = |tipo: &str, params: Value| EntityKind::Gerador {
        tipo: tipo.to_string(),
        params,
    };
    let (nome, kind, tags, pos): (&str, EntityKind, Vec<&str>, Vec3) = match tipo {
        TipoNovo::Terreno => {
            let mut spec = generators::TerrainSpec::default();
            spec.parametros.tamanho = Vec2::new(40.0, 40.0);
            spec.parametros.resolucao = 0.5;
            spec.parametros.origem = Vec3::new(-20.0, 0.0, -20.0);
            spec.parametros.seed = s as u64;
            spec.parametros.escala_altura = 2.0;
            spec.espacamento_solo = 0.25;
            spec.regiao_ativa = Some(sim_core::Aabb {
                min: Vec3::new(-3.0, -4.0, -3.0),
                max: Vec3::new(3.0, 6.0, 3.0),
            });
            let params = Value::from_serialize(&spec).unwrap_or_else(|_| Value::map());
            (
                "Terreno",
                gerador("terreno", params),
                vec![],
                Vec3::new(pos.x, 0.0, pos.z),
            )
        }
        TipoNovo::Arvore => (
            "Árvore",
            gerador(
                "arvore",
                Value::map_from([
                    ("especie", Value::Text("Carvalho".into())),
                    ("idade_anos", Value::Float(8.0)),
                    ("seed", Value::Int(s)),
                    ("folhas", Value::Bool(true)),
                ]),
            ),
            vec![world::TAG_NO_CHAO],
            pos,
        ),
        TipoNovo::Rocha => (
            "Rocha",
            gerador(
                "rocha",
                Value::map_from([
                    ("tamanho", Value::Vec3(Vec3::new(1.2, 0.8, 1.0))),
                    ("espacamento", Value::Float(0.1)),
                    ("seed", Value::Int(s)),
                ]),
            ),
            vec![world::TAG_NO_CHAO],
            pos + Vec3::Y * 0.5,
        ),
        TipoNovo::Bloco => (
            "Bloco",
            gerador(
                "bloco",
                Value::map_from([
                    ("tamanho", Value::Vec3(Vec3::ONE)),
                    ("material", Value::Text("terra".into())),
                    ("raio", Value::Float(0.1)),
                ]),
            ),
            vec![],
            pos + Vec3::Y * 0.6,
        ),
        TipoNovo::Corpo => (
            "Corpo",
            EntityKind::Corpo {
                def: Value::map_from([
                    ("species", Value::Text("Humanoid".into())),
                    ("height", Value::Float(1.75)),
                    ("mass", Value::Float(70.0)),
                    ("seed", Value::Int(s)),
                ]),
                controlador: Some("equilibrio".into()),
            },
            vec![world::TAG_NO_CHAO],
            pos + Vec3::Y * 0.02,
        ),
        TipoNovo::Sdf => (
            "Forma SDF",
            EntityKind::Sdf {
                forma: Value::map_from([
                    ("tipo", Value::Text("esfera".into())),
                    ("raio", Value::Float(0.5)),
                    ("raio_particula", Value::Float(0.06)),
                    ("rigido", Value::Bool(true)),
                ]),
                material: "pedra".into(),
            },
            vec![],
            pos + Vec3::Y * 1.0,
        ),
        TipoNovo::Camera => {
            let mut c =
                camera.unwrap_or_else(|| CameraDef::free(&id, pos + Vec3::new(0.0, 3.0, 8.0)));
            c.id = id.clone();
            if c.name.is_empty() || c.name == "Editor" {
                c.name = format!("Câmera {id}");
            }
            let op = SceneOp::Camera(world::CameraOp::Adicionar { camera: c });
            return (op, id);
        }
        TipoNovo::Nuvem => (
            "Nuvem",
            EntityKind::Fonte(SourceDef::Nuvem {
                umidade: 0.8,
                altitude: 12.0,
                area: Vec2::new(4.0, 4.0),
                taxa: 20.0,
                deriva: true,
            }),
            vec![],
            Vec3::new(pos.x, 0.0, pos.z),
        ),
        TipoNovo::Nascente => (
            "Nascente",
            EntityKind::Fonte(SourceDef::Nascente {
                taxa: 2.0,
                material: "agua".into(),
                velocidade: Vec3::ZERO,
            }),
            vec![],
            pos + Vec3::Y * 0.5,
        ),
        TipoNovo::Vento => (
            "Vento",
            EntityKind::Fonte(SourceDef::Vento {
                direcao: Vec3::X,
                velocidade: 5.0,
                rajada: 1.0,
                area: Some(Vec3::new(8.0, 6.0, 8.0)),
            }),
            vec![],
            pos,
        ),
        TipoNovo::Ignicao => (
            "Ponto de ignição",
            EntityKind::Fonte(SourceDef::Ignicao {
                pos: Vec3::ZERO,
                temperatura: 600.0,
                raio: 0.5,
                instante: 1.0,
            }),
            vec![],
            pos,
        ),
        TipoNovo::Temperatura => (
            "Temperatura regional",
            EntityKind::Fonte(SourceDef::Temperatura {
                curva: TemperatureCurve {
                    base: Some(30.0),
                    por_hora: vec![(6.0, -4.0), (14.0, 5.0), (22.0, -2.0)],
                    por_estacao: Vec::new(),
                },
                area: Some(Vec3::new(6.0, 4.0, 6.0)),
            }),
            vec![],
            pos,
        ),
        TipoNovo::Marcador => (
            "Marcador",
            EntityKind::Marcador {
                tipo: "ponto".into(),
                props: Default::default(),
            },
            vec![],
            pos,
        ),
        TipoNovo::Luz => (
            "Luz",
            EntityKind::Luz(LightDef {
                tipo: LightKind::Ponto,
                cor: [1.0, 0.85, 0.6],
                intensidade: 3.0,
                alcance: 10.0,
                angulo_deg: 45.0,
                sombras: false,
                acompanha_sol: false,
            }),
            vec![],
            pos + Vec3::Y * 2.0,
        ),
        TipoNovo::Modelo => (
            "Caixa",
            EntityKind::Modelo(Box::new(ModeloDef {
                caminho: "forma:caixa".into(),
                material: "madeira".into(),
                fisica: Some(FisicaDef {
                    tipo: TipoCorpo::Dinamico,
                    ..Default::default()
                }),
                ..Default::default()
            })),
            vec![],
            pos + Vec3::Y * 0.6,
        ),
        TipoNovo::Personagem => (
            "Personagem",
            EntityKind::Modelo(Box::new(ModeloDef {
                caminho: "forma:capsula".into(),
                personagem: Some(PersonagemDef::default()),
                ..Default::default()
            })),
            vec![],
            // a origem do personagem fica nos pés
            pos,
        ),
        TipoNovo::Veiculo => (
            "Veículo",
            EntityKind::Modelo(Box::new(ModeloDef {
                caminho: "forma:caixa".into(),
                material: "aco".into(),
                fisica: Some(FisicaDef {
                    tipo: TipoCorpo::Dinamico,
                    massa: Some(1200.0),
                    ..Default::default()
                }),
                veiculo: Some(VeiculoDef {
                    rodas: super::inspetor_hibrido::quatro_rodas(0.6, 0.6, 0.35),
                    ..Default::default()
                }),
                ..Default::default()
            })),
            vec![],
            pos + Vec3::Y * 1.2,
        ),
        TipoNovo::Sprite => (
            "Sprite",
            EntityKind::Sprite(Box::new(SpriteDef {
                voltado: cena.dim == sim_core::Dim::D3,
                ..Default::default()
            })),
            vec![],
            pos + Vec3::Y * 0.5,
        ),
        TipoNovo::Emissor => ("Emissor", EntityKind::Emissor(Box::default()), vec![], pos),
    };
    let mut e = SceneEntity::new(&id, kind).named(nome).at(pos);
    e = e.with_tags(&tags);
    // o teclado comanda quem tem esta etiqueta: o primeiro personagem da cena já sai andando
    if tipo == TipoNovo::Personagem
        && !cena
            .entidades
            .iter()
            .any(|x| x.tags.iter().any(|t| t == "jogador"))
    {
        e.tags.push("jogador".into());
    }
    (
        SceneOp::AdicionarEntidade {
            entidade: e,
            indice: None,
        },
        id,
    )
}

fn icone(no: &NoCena) -> &'static str {
    match no.tipo.as_str() {
        "gerador" => "G",
        "asset" => "A",
        "sdf" => "S",
        "corpo" => "B",
        "prefab" => "P",
        "camera" => "C",
        "fonte" => "F",
        "pintura" => "T",
        "marcador" => "M",
        "luz" => "L",
        "modelo" => "D",
        "sprite" => "I",
        "emissor" => "E",
        _ => "?",
    }
}

impl EditorApp {
    /// Acrescenta uma entidade do tipo dado no foco do viewport (ou na posição dada).
    pub(crate) fn adicionar(
        &mut self,
        tipo: TipoNovo,
        id: Option<&str>,
        pos: Option<Vec3>,
    ) -> Result<String, String> {
        let d = self.dados.as_ref().ok_or("nenhum projeto aberto")?;
        let pos = pos.unwrap_or(self.vp.foco);
        let camera =
            (tipo == TipoNovo::Camera).then(|| self.camera.def_da_pose("camera", "Câmera"));
        let (op, id) = nova_entidade(&d.cena, tipo, id, pos, camera);
        self.fila.push(Comando::Aplicar {
            ops: vec![op],
            selecionar: vec![id.clone()],
        });
        Ok(id)
    }

    /// Remove as entidades selecionadas (da cena autoral; um passo de desfazer).
    pub(crate) fn remover_selecao(&mut self) {
        let Some(d) = &self.dados else {
            return;
        };
        let ids: Vec<String> = self
            .modelo
            .r::<crate::ecs::Selecao>()
            .ids
            .iter()
            .filter(|id| d.cena.entity(id).is_some())
            .cloned()
            .collect();
        if ids.is_empty() {
            self.avisar_erro(
                "nada removível selecionado (filhos de prefab saem pelo prefab)".into(),
            );
            return;
        }
        let ops = ids
            .iter()
            .map(|id| SceneOp::RemoverEntidade { id: id.clone() })
            .collect();
        self.fila.push(Comando::Aplicar {
            ops,
            selecionar: Vec::new(),
        });
        self.modelo.selecionar(Vec::new());
    }

    /// Duplica a seleção (deslocada 1 m em x).
    pub(crate) fn duplicar_selecao(&mut self) {
        let Some(d) = &self.dados else {
            return;
        };
        let mut cena = (*d.cena).clone();
        let mut ops = Vec::new();
        let mut novos = Vec::new();
        for id in self.modelo.r::<crate::ecs::Selecao>().ids.clone() {
            let Some(e) = cena.entity(&id).cloned() else {
                continue;
            };
            let novo = cena.unique_id(&id);
            let mut c = e.clone();
            c.id = novo.clone();
            c.nome = format!(
                "{} (cópia)",
                if e.nome.is_empty() { &e.id } else { &e.nome }
            );
            c.transform.translation += Vec3::X;
            let op = match &mut c.kind {
                EntityKind::Camera(cam) => {
                    cam.id = novo.clone();
                    cam.name = c.nome.clone();
                    if let world::CameraMode::Free { position, .. } = &mut cam.mode {
                        *position += Vec3::X;
                    }
                    SceneOp::Camera(world::CameraOp::Adicionar {
                        camera: cam.clone(),
                    })
                }
                _ => SceneOp::AdicionarEntidade {
                    entidade: c.clone(),
                    indice: None,
                },
            };
            cena.entidades.push(c);
            ops.push(op);
            novos.push(novo);
        }
        if ops.is_empty() {
            return;
        }
        self.fila.push(Comando::Aplicar {
            ops,
            selecionar: novos,
        });
    }

    fn menu_adicionar(&mut self, ui: &mut egui::Ui) {
        let mut tipo = None;
        ui.menu_button("Gerador", |ui| {
            for (t, n) in [
                (TipoNovo::Terreno, "Terreno"),
                (TipoNovo::Arvore, "Árvore"),
                (TipoNovo::Rocha, "Rocha"),
                (TipoNovo::Bloco, "Bloco de partículas"),
            ] {
                if ui.button(n).clicked() {
                    tipo = Some(t);
                }
            }
        });
        if ui.button("Corpo (gerador de corpos)").clicked() {
            tipo = Some(TipoNovo::Corpo);
        }
        if ui.button("Forma SDF").clicked() {
            tipo = Some(TipoNovo::Sdf);
        }
        ui.menu_button("Modelo com malha", |ui| {
            for (t, n) in [
                (TipoNovo::Modelo, "Caixa com física"),
                (TipoNovo::Personagem, "Personagem"),
                (TipoNovo::Veiculo, "Veículo"),
            ] {
                if ui.button(n).clicked() {
                    tipo = Some(t);
                }
            }
            ui.separator();
            self.arquivos_para_cena(ui, &crate::arrastar::MODELOS);
        });
        ui.menu_button("Sprite", |ui| {
            if ui.button("Sprite vazio").clicked() {
                tipo = Some(TipoNovo::Sprite);
            }
            ui.separator();
            self.arquivos_para_cena(ui, &[".png"]);
        });
        if ui.button("Emissor de efeito").clicked() {
            tipo = Some(TipoNovo::Emissor);
        }
        let arquivos = self.cadastro.arquivos().to_vec();
        ui.menu_button("Asset em partículas", |ui| {
            let assets: Vec<&String> = arquivos
                .iter()
                .filter(|f| {
                    f.ends_with(".asset.ron")
                        || f.ends_with(".glb")
                        || f.ends_with(".gltf")
                        || f.ends_with(".sdf.ron")
                        || f.ends_with(".gen.ron")
                })
                .collect();
            if assets.is_empty() {
                ui.label("nenhum asset no projeto");
            }
            for a in assets {
                if ui.button(a).clicked() {
                    self.adicionar_asset(a, false);
                    ui.close();
                }
            }
            ui.separator();
            for a in arquivos
                .iter()
                .filter(|f| f.ends_with(".mhm") || f.ends_with(".osim") || f.ends_with(".body.ron"))
            {
                if ui.button(format!("corpo de {a}")).clicked() {
                    self.adicionar_asset(a, true);
                    ui.close();
                }
            }
        });
        ui.menu_button("Prefab da biblioteca", |ui| {
            let prefabs: Vec<&String> = arquivos
                .iter()
                .filter(|f| f.ends_with(".prefab.ron"))
                .collect();
            if prefabs.is_empty() {
                ui.label("nenhum prefab no projeto");
            }
            for p in prefabs {
                if ui.button(p).clicked() {
                    self.colocar_prefab(p, None, None);
                    ui.close();
                }
            }
        });
        if ui.button("Câmera (na vista atual)").clicked() {
            tipo = Some(TipoNovo::Camera);
        }
        ui.menu_button("Fonte de clima", |ui| {
            for (t, n) in [
                (TipoNovo::Nuvem, "Nuvem"),
                (TipoNovo::Nascente, "Nascente"),
                (TipoNovo::Vento, "Vento regional"),
                (TipoNovo::Ignicao, "Ponto de ignição"),
                (TipoNovo::Temperatura, "Temperatura regional"),
            ] {
                if ui.button(n).clicked() {
                    tipo = Some(t);
                }
            }
        });
        if ui.button("Marcador").clicked() {
            tipo = Some(TipoNovo::Marcador);
        }
        if ui.button("Luz").clicked() {
            tipo = Some(TipoNovo::Luz);
        }
        if let Some(t) = tipo {
            if let Err(e) = self.adicionar(t, None, None) {
                self.avisar_erro(e);
            }
            ui.close();
        }
    }

    /// Arquivos do projeto que entram na cena como modelo ou sprite; nos modelos, também o
    /// Blender.
    fn arquivos_para_cena(&mut self, ui: &mut egui::Ui, extensoes: &[&str]) {
        let lista = self.cadastro.com_extensao(extensoes);
        if lista.is_empty() {
            ui.label("nenhum no projeto (arraste um arquivo para o viewport)");
        }
        for a in lista {
            ui.horizontal(|ui| {
                if ui.button(&a).clicked() {
                    let ponto = Some(self.vp.foco);
                    let abs = self.cadastro.absoluto(&a);
                    if let Some(p) = abs
                        && let Err(e) = self.soltar_arquivos(vec![p], ponto)
                    {
                        self.avisar_erro(e);
                    }
                    ui.close();
                }
                if !a.ends_with(".png") && ui.small_button("Blender").clicked() {
                    self.fila.push(Comando::AbrirNoBlender(a.clone()));
                    ui.close();
                }
            });
        }
    }

    /// Acrescenta um asset (ou corpo de arquivo) do projeto no foco.
    pub(crate) fn adicionar_asset(&mut self, caminho: &str, corpo: bool) {
        let Some(d) = &self.dados else {
            return;
        };
        let stem = caminho
            .rsplit('/')
            .next()
            .unwrap_or(caminho)
            .split('.')
            .next()
            .unwrap_or("asset");
        let id = d.cena.unique_id(stem);
        let kind = if corpo {
            EntityKind::Corpo {
                def: Value::Text(caminho.to_string()),
                controlador: Some("equilibrio".into()),
            }
        } else {
            EntityKind::Asset {
                caminho: caminho.to_string(),
                materiais: Default::default(),
            }
        };
        let e = SceneEntity::new(&id, kind)
            .named(stem)
            .at(self.vp.foco + Vec3::Y * 0.8)
            .with_tags(&[world::TAG_NO_CHAO]);
        self.fila.push(Comando::Aplicar {
            ops: vec![SceneOp::AdicionarEntidade {
                entidade: e,
                indice: None,
            }],
            selecionar: vec![id],
        });
    }

    /// Coloca um prefab do projeto.
    pub(crate) fn colocar_prefab(&mut self, caminho: &str, id: Option<String>, pos: Option<Vec3>) {
        let Some(d) = &self.dados else {
            return;
        };
        let stem = caminho
            .rsplit('/')
            .next()
            .unwrap_or(caminho)
            .split('.')
            .next()
            .unwrap_or("prefab");
        let id = id.unwrap_or_else(|| d.cena.unique_id(stem));
        self.fila.push(Comando::Aplicar {
            ops: vec![SceneOp::ColocarPrefab {
                id: Some(id.clone()),
                caminho: caminho.to_string(),
                params: Default::default(),
                transform: Transform {
                    translation: pos.unwrap_or(self.vp.foco),
                    ..Transform::default()
                },
                nome: stem.to_string(),
            }],
            selecionar: vec![id],
        });
    }

    fn linha_no(
        &mut self,
        ui: &mut egui::Ui,
        no: &NoCena,
        selecionado: bool,
        filhos: &[(NoCena, bool)],
    ) {
        let renomeando = self
            .ui
            .renomeando
            .as_ref()
            .is_some_and(|(id, _)| *id == no.id);
        if renomeando {
            let mut aplicar = None;
            let mut cancelar = false;
            if let Some((_, texto)) = &mut self.ui.renomeando {
                ui.horizontal(|ui| {
                    let r = ui.add(egui::TextEdit::singleline(texto).desired_width(160.0));
                    r.request_focus();
                    if r.lost_focus() {
                        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                            cancelar = true;
                        } else {
                            aplicar = Some(texto.clone());
                        }
                    }
                });
            }
            if let Some(nome) = aplicar {
                if !nome.trim().is_empty() && nome != no.nome {
                    self.fila.push(Comando::Aplicar {
                        ops: vec![SceneOp::Renomear {
                            id: no.id.clone(),
                            nome: Some(nome.trim().to_string()),
                            novo_id: None,
                        }],
                        selecionar: Vec::new(),
                    });
                }
                self.ui.renomeando = None;
            }
            if cancelar {
                self.ui.renomeando = None;
            }
            return;
        }
        let mut texto = egui::text::LayoutJob::default();
        let cor = if no.vivo {
            ui.visuals().text_color()
        } else {
            ui.visuals().weak_text_color()
        };
        texto.append(
            &format!("[{}] ", icone(no)),
            0.0,
            egui::TextFormat::simple(egui::FontId::monospace(11.0), cor.gamma_multiply(0.7)),
        );
        texto.append(
            &no.nome,
            0.0,
            egui::TextFormat::simple(egui::FontId::proportional(13.0), cor),
        );
        let extra = format!("  {}", no.detalhe);
        texto.append(
            &extra,
            0.0,
            egui::TextFormat::simple(
                egui::FontId::proportional(11.0),
                ui.visuals().weak_text_color(),
            ),
        );
        let r = ui.selectable_label(selecionado, texto);
        let r = r.on_hover_text(format!(
            "id: {}\ntipo: {}\npartículas: {}{}",
            no.id,
            no.tipo,
            no.particulas,
            if no.vivo {
                ""
            } else {
                "\n(morta no mundo vivo)"
            }
        ));
        if r.clicked() {
            if ui.input(|i| i.modifiers.command) {
                self.modelo.alternar_selecao(&no.id);
            } else {
                self.modelo.selecionar(vec![no.id.clone()]);
            }
        }
        if r.double_clicked() {
            self.modelo.selecionar(vec![no.id.clone()]);
            self.fila.push(Comando::FocarSelecao);
        }
        r.context_menu(|ui| {
            if ui.button("Focar (F)").clicked() {
                self.modelo.selecionar(vec![no.id.clone()]);
                self.fila.push(Comando::FocarSelecao);
                ui.close();
            }
            if no.autoral {
                if ui.button("Renomear").clicked() {
                    self.ui.renomeando = Some((no.id.clone(), no.nome.clone()));
                    ui.close();
                }
                if no.tipo == "modelo"
                    && !no.detalhe.starts_with("forma:")
                    && ui.button("Abrir no Blender").clicked()
                {
                    self.fila.push(Comando::AbrirNoBlender(no.detalhe.clone()));
                    ui.close();
                }
                if ui.button("Duplicar").clicked() {
                    self.modelo.selecionar(vec![no.id.clone()]);
                    self.duplicar_selecao();
                    ui.close();
                }
                if ui.button("Remover").clicked() {
                    self.modelo.selecionar(vec![no.id.clone()]);
                    self.remover_selecao();
                    ui.close();
                }
            }
            if no.categoria == Categoria::Camera {
                ui.separator();
                if ui.button("Ver por esta câmera").clicked() {
                    self.fila.push(Comando::Vista {
                        fonte: FonteVista::Cena(no.id.clone()),
                        transicao_s: self.ui.transicao_camera,
                    });
                    ui.close();
                }
                if ui.button("Ativar no jogo").clicked() {
                    self.fila.push(Comando::AtivarCamera {
                        id: no.id.clone(),
                        transicao_s: self.ui.transicao_camera,
                    });
                    ui.close();
                }
            }
        });
        if !filhos.is_empty() {
            egui::CollapsingHeader::new(format!("{} filhos", filhos.len()))
                .id_salt(("filhos", &no.id))
                .default_open(false)
                .show(ui, |ui| {
                    for (f, s) in filhos {
                        self.linha_no(ui, f, *s, &[]);
                    }
                });
        }
    }

    /// Painel da hierarquia.
    pub(crate) fn painel_hierarquia(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.menu_button("Adicionar", |ui| self.menu_adicionar(ui));
            let tem = self.modelo.selecao_principal().is_some();
            if ui.add_enabled(tem, egui::Button::new("Remover")).clicked() {
                self.remover_selecao();
            }
            if ui.add_enabled(tem, egui::Button::new("Duplicar")).clicked() {
                self.duplicar_selecao();
            }
            if ui.add_enabled(tem, egui::Button::new("Renomear")).clicked()
                && let Some(id) = self.modelo.selecao_principal()
            {
                let nome = self.modelo.no(&id).map(|n| n.nome).unwrap_or_default();
                self.ui.renomeando = Some((id, nome));
            }
        });
        ui.add(
            egui::TextEdit::singleline(&mut self.ui.filtro_hierarquia)
                .hint_text("filtrar por nome, id ou tipo")
                .desired_width(f32::INFINITY),
        );
        let filtro = self.ui.filtro_hierarquia.trim().to_lowercase();
        let nos = self.modelo.nos();
        for cat in Categoria::TODAS {
            let da_cat: Vec<&(NoCena, bool)> = nos
                .iter()
                .filter(|(n, _)| n.categoria == cat && n.pai.is_none())
                .filter(|(n, _)| {
                    filtro.is_empty()
                        || n.nome.to_lowercase().contains(&filtro)
                        || n.id.to_lowercase().contains(&filtro)
                        || n.tipo.contains(&filtro)
                        || n.detalhe.to_lowercase().contains(&filtro)
                })
                .collect();
            if da_cat.is_empty() {
                continue;
            }
            egui::CollapsingHeader::new(format!("{} ({})", cat.nome(), da_cat.len()))
                .id_salt(("categoria", cat.nome()))
                .default_open(true)
                .show(ui, |ui| {
                    for (no, sel) in da_cat {
                        let filhos: Vec<(NoCena, bool)> = nos
                            .iter()
                            .filter(|(f, _)| f.pai.as_deref() == Some(no.id.as_str()))
                            .cloned()
                            .collect();
                        self.linha_no(ui, no, *sel, &filhos);
                    }
                });
        }
        let orfaos: Vec<&(NoCena, bool)> = nos
            .iter()
            .filter(|(n, _)| {
                n.pai
                    .as_ref()
                    .is_some_and(|p| !nos.iter().any(|(x, _)| &x.id == p))
            })
            .collect();
        if !orfaos.is_empty() {
            egui::CollapsingHeader::new(format!("Regiões e grupos ({})", orfaos.len()))
                .id_salt("orfaos")
                .show(ui, |ui| {
                    for (no, sel) in orfaos {
                        self.linha_no(ui, no, *sel, &[]);
                    }
                });
        }
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn so_o_primeiro_personagem_e_o_jogador() {
        let mut cena = Scene::<GameRules>::default();
        let mut novo = |tipo| {
            let (op, _) = nova_entidade(&cena, tipo, None, Vec3::ZERO, None);
            let SceneOp::AdicionarEntidade { entidade, .. } = op else {
                panic!("{op:?}");
            };
            let tem = entidade.tags.iter().any(|t| t == "jogador");
            cena.entidades.push(entidade);
            tem
        };
        assert!(!novo(TipoNovo::Modelo));
        assert!(novo(TipoNovo::Personagem));
        assert!(!novo(TipoNovo::Personagem));
    }
}
