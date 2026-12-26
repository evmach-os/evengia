//! Comandos do editor: tudo que menus, atalhos, painéis e roteiros pedem vira um [`Comando`],
//! executado no começo do quadro seguinte. O que muda o mundo passa pela API (`Author::User`).

use crate::app::{EditorApp, Tarefa};
use crate::camera_editor::{FonteVista, ModoVista};
use crate::captura::visualizacao_por_nome;
use crate::ecs::EstadoVisual;
use crate::replay_passo::ReplayPassoAPasso;
use crate::versoes::{Tipo, snapshot_nao_abre};
use render::{DebugView, QualityPreset};
use std::path::{Path, PathBuf};
use world::{Author, SceneOp};

/// Alvo de um print da janela.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecortePrint {
    /// Só o viewport (com gizmos e ícones).
    Viewport,
    /// A janela inteira.
    Janela,
}

/// Comando do editor.
#[derive(Clone, Debug)]
pub enum Comando {
    /// Cria um projeto a partir do modelo e abre.
    NovoProjeto {
        /// Pasta (vazia ou inexistente).
        pasta: PathBuf,
        /// Nome.
        nome: String,
        /// Modelo de jogo (`None` = o básico).
        modelo: Option<String>,
    },
    /// Abre um projeto.
    AbrirProjeto {
        /// Pasta.
        pasta: PathBuf,
        /// Cena (relativa; `None` = a inicial).
        cena: Option<String>,
    },
    /// Fecha o projeto.
    FecharProjeto,
    /// Abre outra cena do projeto.
    AbrirCena(String),
    /// Salva a cena (vazio = o arquivo atual).
    SalvarCena(String),
    /// Empacota o projeto (caminho do `.evpack`).
    Empacotar(PathBuf),
    /// Valida o projeto.
    Validar,
    /// Aplica operações de cena (autor usuário) como um passo de desfazer.
    Aplicar {
        /// Operações.
        ops: Vec<SceneOp>,
        /// Ids a selecionar depois (vazio = mantém).
        selecionar: Vec<String>,
    },
    /// Move uma entidade pela API (de topo: `Transformar` com desfazer; filho de prefab ou
    /// criada em jogo: só no mundo vivo).
    MoverVivo {
        /// Entidade.
        id: String,
        /// Transformação nova.
        transform: sim_core::Transform,
    },
    /// Desfaz.
    Desfazer,
    /// Refaz.
    Refazer,
    /// Seleciona.
    Selecionar(Vec<String>),
    /// Toca.
    Tocar,
    /// Pausa.
    Pausar,
    /// Alterna tocar/pausar.
    AlternarTocar,
    /// Avança N passos.
    Passo(u32),
    /// Volta N passos.
    Voltar(u32),
    /// Volta até um passo do anel.
    VoltarAte(u64),
    /// Multiplicador de tempo.
    Velocidade(f32),
    /// Ritmo da simulação: adaptativo (o governador escolhe o passo pelo custo medido) ou passo
    /// fixo (s; `Fixo(0)` = o passo da cena).
    Ritmo(api::engine::Ritmo),
    /// Refaz o mundo vivo a partir da cena autoral ("parar").
    Reiniciar,
    /// Acelera eras.
    AcelerarEras {
        /// Anos.
        anos: f64,
        /// Snapshot ao fim.
        snapshot: Option<String>,
    },
    /// Abre o mundo numa era.
    AbrirEra(String),
    /// Salva snapshot.
    SalvarSnapshot(String),
    /// Carrega snapshot.
    CarregarSnapshot(String),
    /// Começa a gravar replay.
    GravarReplay(String),
    /// Para a gravação.
    PararGravacao,
    /// Reproduz um replay inteiro (confere os hashes).
    ReproduzirReplay(String),
    /// Abre um replay para reprodução passo a passo.
    AbrirReplay(PathBuf),
    /// Avança N passos no replay aberto.
    AvancarReplay(u32),
    /// Fecha o replay passo a passo.
    FecharReplay,
    /// Visualização de depuração.
    Visualizacao(DebugView),
    /// Malhas (padrão) ou a depuração por partículas.
    ModoVisual(render::VisualMode),
    /// Qualidade.
    Qualidade(QualityPreset),
    /// O viewport mostra outra fonte (com a duração dada; 0 = corte seco).
    Vista {
        /// Fonte.
        fonte: FonteVista,
        /// Duração da transição, s.
        transicao_s: f32,
    },
    /// Projeção do editor.
    ModoVista(ModoVista),
    /// Ativa uma câmera no mundo vivo (com transição).
    AtivarCamera {
        /// Id.
        id: String,
        /// Duração, s.
        transicao_s: f32,
    },
    /// Enquadra a seleção.
    FocarSelecao,
    /// Print da janela (aplicado quando a imagem chegar).
    Print {
        /// Arquivo PNG.
        arquivo: PathBuf,
        /// Recorte.
        recorte: RecortePrint,
    },
    /// Print pela captura da engine (o caminho do MCP).
    PrintCaptura {
        /// Arquivo PNG.
        arquivo: PathBuf,
        /// Câmera (`editor`, vazio = ativa, `head:<id>`, id).
        camera: String,
        /// Visualização (nome do contrato).
        visualizacao: String,
    },
    /// Para o jogo: o mundo volta ao estado da cena.
    PararJogo,
    /// Abre o jogo de verdade em outra janela.
    JogarEmJanela,
    /// Fecha a janela do jogo.
    FecharJanelaJogo,
    /// Exporta o jogo.
    Exportar(crate::exportar_jogo::Campos),
    /// Refaz a comparação da janela de materiais.
    ConferirMateriais,
    /// Abre um modelo do projeto no Blender (vazio = só o Blender).
    AbrirNoBlender(String),
    /// Sai do editor.
    Sair,
}

impl EditorApp {
    /// Executa os comandos da fila.
    pub(crate) fn executar_fila(&mut self, ctx: &egui::Context) {
        let fila = std::mem::take(&mut self.fila);
        for c in fila {
            let descricao = format!("{c:?}");
            if let Err(e) = self.executar(ctx, c) {
                tracing::warn!("comando falhou: {e}");
                self.avisar_erro(e.clone());
                if let Some(r) = &mut self.roteiro {
                    r.registrar_erro(&format!("{}: {e}", resumir(&descricao)));
                }
            }
        }
    }

    /// Executa um comando.
    pub(crate) fn executar(&mut self, ctx: &egui::Context, c: Comando) -> Result<(), String> {
        match c {
            Comando::NovoProjeto {
                pasta,
                nome,
                modelo,
            } => {
                self.criar_projeto(pasta, nome, modelo, None);
                Ok(())
            }
            Comando::PararJogo => self.parar_jogo(),
            Comando::JogarEmJanela => self.abrir_janela_jogo(ctx),
            Comando::FecharJanelaJogo => {
                if let Some(j) = &self.janela_jogo {
                    j.fechar();
                }
                Ok(())
            }
            Comando::Exportar(c) => self.exportar(c),
            Comando::ConferirMateriais => {
                self.reler_materiais();
                Ok(())
            }
            Comando::AbrirNoBlender(c) => self.abrir_no_blender(&c),
            Comando::Desfazer => self.desfazer_ou_refazer(false),
            Comando::Refazer => self.desfazer_ou_refazer(true),
            Comando::Tocar => self.tocar(),
            Comando::AlternarTocar => {
                let tocando = self
                    .sessao
                    .as_ref()
                    .is_some_and(|s| s.handle.painel().tocando);
                if tocando {
                    self.executar_na_engine(Comando::Pausar)
                } else {
                    self.tocar()
                }
            }
            Comando::AbrirProjeto { pasta, cena } => {
                self.abrir_projeto(pasta, cena);
                Ok(())
            }
            Comando::FecharProjeto => {
                self.fechar_projeto();
                Ok(())
            }
            Comando::Sair => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                Ok(())
            }
            Comando::Visualizacao(v) => {
                self.modelo.m::<EstadoVisual>().visualizacao = v;
                Ok(())
            }
            Comando::ModoVisual(m) => {
                self.modelo.m::<EstadoVisual>().modo_visual = m;
                tracing::info!("viewport: {}", crate::paineis::nome_modo_visual(m));
                Ok(())
            }
            Comando::Qualidade(q) => {
                self.modelo.m::<EstadoVisual>().qualidade = q;
                Ok(())
            }
            Comando::Vista { fonte, transicao_s } => {
                self.camera.trocar_fonte(fonte, transicao_s);
                Ok(())
            }
            Comando::ModoVista(m) => {
                let d = self.camera.duracao_transicao;
                self.camera.trocar_modo(m, d);
                Ok(())
            }
            Comando::Selecionar(ids) => {
                self.modelo.selecionar(ids);
                Ok(())
            }
            Comando::FocarSelecao => {
                self.focar_selecao();
                Ok(())
            }
            Comando::Print { arquivo, recorte } => {
                let m = self.cache.mesh_stats();
                tracing::info!(
                    "print {}: extração {:.1} ms; malhas: {} corpo(s), {} peça(s) ({} quebrada(s), {} pelas partículas), {} rocha(s) | peças {:.1} ms, total {:.1} ms, {} triângulos",
                    arquivo.display(),
                    self.vp.ms_extracao,
                    m.bodies,
                    m.pieces,
                    m.broken_pieces,
                    m.pieces_over_budget,
                    m.rocks,
                    m.pieces_ms,
                    m.total_ms,
                    m.triangles
                );
                self.pedir_print(ctx, arquivo, recorte);
                Ok(())
            }
            Comando::AbrirReplay(caminho) => {
                let s = self.sessao.as_ref().ok_or("nenhum projeto aberto")?;
                let h = s.handle.clone();
                self.antes_de_abrir(Tipo::Replay, &caminho, &caminho.display().to_string())?;
                let r = ReplayPassoAPasso::abrir(&h, &caminho)?;
                self.replay = Some(r);
                self.modelo
                    .m::<crate::ecs::Paineis>()
                    .mostrar(crate::ecs::Aba::Replays);
                Ok(())
            }
            Comando::AvancarReplay(n) => {
                let s = self.sessao.as_ref().ok_or("nenhum projeto aberto")?;
                let r = self.replay.as_mut().ok_or("nenhum replay aberto")?;
                r.avancar(&s.handle, n)
            }
            Comando::FecharReplay => {
                self.replay = None;
                Ok(())
            }
            outro => self.executar_na_engine(outro),
        }
    }

    /// Confere a versão do arquivo; se não abre, mostra por quê numa janela e devolve o erro.
    fn antes_de_abrir(
        &mut self,
        tipo: Tipo,
        arquivo: &Path,
        nome: &str,
    ) -> Result<Option<String>, String> {
        Self::conferir_versao(tipo, arquivo, nome).inspect_err(|e| {
            if self.roteiro.is_none() {
                self.ui.dialogos.formato = Some(e.clone());
            }
        })
    }

    /// Comandos que precisam da engine.
    fn executar_na_engine(&mut self, c: Comando) -> Result<(), String> {
        let s = self
            .sessao
            .as_ref()
            .ok_or_else(|| "nenhum projeto aberto".to_string())?;
        let h = s.handle.clone();
        match c {
            Comando::AbrirCena(cena) => {
                let aviso = match self.cadastro.absoluto(&cena) {
                    Some(a) => self.antes_de_abrir(Tipo::Cena, &a, &cena)?,
                    None => None,
                };
                let info = h
                    .with_mut(|e| e.load_scene(&cena))
                    .map_err(|e| e.to_string())?;
                self.avisar(format!("cena aberta: {}", info.cena));
                self.encerrar_partida();
                self.depois_de_trocar_mundo();
                if let Some(t) = aviso {
                    self.avisar_formato(t);
                }
                Ok(())
            }
            Comando::SalvarCena(caminho) => {
                let rel = h
                    .with_mut(|e| e.save_scene(&caminho))
                    .map_err(|e| e.to_string())?;
                self.avisar(format!("cena salva: {rel}"));
                Ok(())
            }
            Comando::Empacotar(saida) => {
                self.iniciar_tarefa(
                    "empacotando o projeto",
                    Tarefa::texto(h, move |e| {
                        e.pack_project(&saida)
                            .map(|r| format!("pacote gerado: {} ({r:?})", saida.display()))
                            .map_err(|x| x.to_string())
                    }),
                );
                Ok(())
            }
            Comando::Validar => {
                self.iniciar_tarefa("validando o projeto", Tarefa::validacao(h));
                Ok(())
            }
            Comando::Aplicar { ops, selecionar } => {
                let r = h
                    .with_mut(|e| e.apply_ops(ops, Author::User, true))
                    .map_err(|e| e.to_string())?;
                tracing::debug!("aplicado: {:?}", r.ids);
                if !selecionar.is_empty() {
                    self.selecao_pendente = Some(selecionar);
                }
                self.forcar_leitura = true;
                Ok(())
            }
            Comando::MoverVivo { id, transform } => {
                h.with_mut(|e| e.move_entity(&id, transform, Author::User))
                    .map_err(|e| e.to_string())?;
                self.forcar_leitura = true;
                Ok(())
            }
            Comando::Pausar => {
                let (passo, ms, descartados) = h.with_mut(|e| {
                    e.pause();
                    let m = e.metrics();
                    (
                        e.world().sim.step_index,
                        m.passo_ms_medio,
                        m.passos_descartados,
                    )
                });
                tracing::info!(
                    "pausado no passo {passo} (passo médio {ms:.1} ms, tempo parado, não recuperado: {descartados} passo(s))"
                );
                Ok(())
            }
            Comando::Passo(n) => {
                h.with_mut(|e| e.step(n));
                Ok(())
            }
            Comando::Voltar(n) => {
                let st = h.with_mut(|e| e.rewind(n)).map_err(|e| e.to_string())?;
                self.avisar(format!("voltou ao passo {}", st.passo));
                Ok(())
            }
            Comando::VoltarAte(alvo) => {
                let st = h
                    .with_mut(|e| {
                        let atual = e.world().sim.step_index;
                        e.rewind(atual.saturating_sub(alvo) as u32)
                    })
                    .map_err(|e| e.to_string())?;
                self.avisar(format!("voltou ao passo {}", st.passo));
                Ok(())
            }
            Comando::Velocidade(v) => {
                h.with_mut(|e| e.set_speed(v)).map_err(|e| e.to_string())?;
                Ok(())
            }
            Comando::Ritmo(r) => {
                let dt = h
                    .with_mut(|e| e.set_rhythm(r).map(|_| e.dt()))
                    .map_err(|e| e.to_string())?;
                self.avisar(format!(
                    "ritmo da simulação: {} (passo {:.1} ms)",
                    crate::paineis::linha_tempo::texto_ritmo(r),
                    dt * 1000.0
                ));
                Ok(())
            }
            Comando::Reiniciar => {
                h.with_mut(|e| e.load_scene(""))
                    .map_err(|e| e.to_string())?;
                self.avisar("mundo refeito a partir da cena autoral".into());
                self.depois_de_trocar_mundo();
                if self.jogar.partida.is_some() {
                    self.partida_reiniciada();
                    h.with_mut(|e| e.play());
                }
                Ok(())
            }
            Comando::AcelerarEras { anos, snapshot } => {
                self.iniciar_tarefa(
                    &format!("acelerando {anos} anos"),
                    Tarefa::texto(h, move |e| {
                        e.fast_forward(anos, snapshot.as_deref())
                            .map(|r| {
                                format!(
                                    "eras: {anos} anos em {:.2} s (passo {}, {:.1} anos do mundo){}",
                                    r.segundos_parede,
                                    r.estado.passo,
                                    r.estado.anos_mundo,
                                    r.snapshot
                                        .map(|p| format!(", snapshot {}", p.display()))
                                        .unwrap_or_default()
                                )
                            })
                            .map_err(|x| x.to_string())
                    }),
                );
                Ok(())
            }
            Comando::AbrirEra(nome) => {
                let st = h
                    .with_mut(|e| e.open_era(&nome))
                    .map_err(|e| e.to_string())?;
                self.avisar(format!(
                    "era '{nome}' aberta (passo {}, {:.1} anos)",
                    st.passo, st.anos_mundo
                ));
                Ok(())
            }
            Comando::SalvarSnapshot(nome) => {
                let antigo = h
                    .with(|e| e.snapshots())
                    .unwrap_or_default()
                    .iter()
                    .any(|i| i.nome == nome && snapshot_nao_abre(&i.caminho).is_some());
                // só a cópia segura a engine: a cena continua andando enquanto o disco grava
                let i = h
                    .with(|e| e.capturar_snapshot(&nome))
                    .and_then(|c| c.gravar())
                    .map_err(|e| e.to_string())?;
                self.avisar(format!(
                    "snapshot '{}' salvo (passo {}, {} bytes)",
                    i.nome, i.passo, i.tamanho
                ));
                if antigo {
                    self.avisar(format!(
                        "o snapshot '{nome}' de outra versão foi guardado ao lado, com o final .antigo"
                    ));
                }
                self.ui.snapshots_sujos = true;
                Ok(())
            }
            Comando::CarregarSnapshot(nome) => {
                let info = h.with(|e| e.snapshots()).map_err(|e| e.to_string())?;
                if let Some(i) = info.iter().find(|i| i.nome == nome)
                    && let Some(m) = snapshot_nao_abre(&i.caminho)
                {
                    return Err(format!("snapshot '{nome}': {m}"));
                }
                let st = h
                    .with_mut(|e| e.load_snapshot(&nome))
                    .map_err(|e| e.to_string())?;
                self.avisar(format!("snapshot '{nome}' carregado (passo {})", st.passo));
                Ok(())
            }
            Comando::GravarReplay(caminho) => {
                let p = h
                    .with_mut(|e| e.start_replay_recording(&caminho))
                    .map_err(|e| e.to_string())?;
                self.avisar(format!("gravando replay em {}", p.display()));
                Ok(())
            }
            Comando::PararGravacao => {
                let r = h
                    .with_mut(|e| e.stop_replay_recording())
                    .map_err(|e| e.to_string())?;
                self.avisar(format!(
                    "replay salvo: {} ({} passos)",
                    r.caminho.display(),
                    r.passos
                ));
                self.ui.snapshots_sujos = true;
                Ok(())
            }
            Comando::ReproduzirReplay(caminho) => {
                let arquivo = h
                    .with(|e| e.replay_path(&caminho))
                    .map_err(|e| e.to_string())?;
                self.antes_de_abrir(Tipo::Replay, &arquivo, &caminho)?;
                self.iniciar_tarefa(
                    "reproduzindo o replay",
                    Tarefa::texto(h, move |e| {
                        e.play_replay(&caminho)
                            .map(|r| format!("replay {}", r.relatorio.resumo()))
                            .map_err(|x| x.to_string())
                    }),
                );
                Ok(())
            }
            Comando::AtivarCamera { id, transicao_s } => {
                h.with_mut(|e| e.set_active_camera(&id, transicao_s))
                    .map_err(|e| e.to_string())?;
                self.avisar(format!(
                    "câmera ativa do jogo: '{id}' ({})",
                    if transicao_s > 0.0 {
                        format!("transição de {transicao_s:.1} s")
                    } else {
                        "corte seco".into()
                    }
                ));
                Ok(())
            }
            Comando::PrintCaptura {
                arquivo,
                camera,
                visualizacao,
            } => {
                if visualizacao_por_nome(&visualizacao).is_none() {
                    return Err(format!("visualização '{visualizacao}' desconhecida"));
                }
                let t0 = std::time::Instant::now();
                let png = h
                    .with(|e| {
                        e.screenshot(api::CaptureRequest {
                            camera: camera.clone(),
                            largura: 0,
                            altura: 0,
                            visualizacao: visualizacao.clone(),
                        })
                    })
                    .map_err(|e| e.to_string())?;
                let ms = t0.elapsed().as_secs_f64() * 1000.0;
                if let Some(p) = arquivo.parent() {
                    std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
                }
                std::fs::write(&arquivo, &png.bytes).map_err(|e| e.to_string())?;
                let m = format!(
                    "print pela captura ('{camera}', {}×{}) em {ms:.1} ms: {}",
                    png.largura,
                    png.altura,
                    arquivo.display()
                );
                self.avisar(m);
                if let Some(r) = &mut self.roteiro {
                    r.registrar_captura(ms);
                }
                Ok(())
            }
            outro => Err(format!("comando sem execução: {outro:?}")),
        }
    }
}

fn resumir(s: &str) -> String {
    if s.chars().count() > 120 {
        s.chars().take(120).collect::<String>() + "…"
    } else {
        s.to_string()
    }
}
