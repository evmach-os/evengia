//! Roteiros de automação (`--roteiro arquivo.ron`): uma sequência de comandos do editor
//! executada sem humano (abrir ou criar projeto, adicionar entidades, selecionar, aplicar
//! operações, desfazer, trocar câmera e visualização, tocar, voltar no tempo, prints do viewport
//! e pela captura da engine, sair). Exemplos em `crates/editor/roteiros/`.
//!
//! Caminhos aceitam `{temp}` (pasta temporária do sistema), `{roteiro}` (pasta do roteiro) e
//! `{saida}` (pasta de saída: `--saida`, o campo `saida` do roteiro ou `{temp}/evengia-roteiro`).

use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Tipo de entidade para [`Passo::Adicionar`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
pub enum TipoNovo {
    /// Gerador de terreno.
    Terreno,
    /// Gerador de árvore.
    Arvore,
    /// Gerador de rocha.
    Rocha,
    /// Bloco de partículas.
    Bloco,
    /// Corpo articulado (gerador de corpos).
    Corpo,
    /// Forma SDF (esfera).
    Sdf,
    /// Câmera livre na pose do viewport.
    Camera,
    /// Nuvem.
    Nuvem,
    /// Nascente.
    Nascente,
    /// Vento regional.
    Vento,
    /// Ponto de ignição.
    Ignicao,
    /// Curva de temperatura regional.
    Temperatura,
    /// Marcador.
    Marcador,
    /// Luz pontual.
    Luz,
    /// Modelo com malha: caixa com física.
    Modelo,
    /// Modelo com movimento de personagem.
    Personagem,
    /// Modelo com quatro rodas.
    Veiculo,
    /// Sprite.
    Sprite,
    /// Emissor de efeito.
    Emissor,
}

/// Passo de um roteiro.
#[derive(Clone, Debug, Deserialize)]
pub enum Passo {
    /// Cria um projeto do modelo (apaga a pasta antes, com `substituir`) e abre.
    CriarProjeto {
        /// Pasta.
        pasta: String,
        /// Nome.
        nome: String,
        /// Apaga a pasta se existir.
        #[serde(default)]
        substituir: bool,
        /// Cena a abrir.
        #[serde(default)]
        cena: Option<String>,
        /// Modelo de jogo: nome da pasta em `templates/jogos` (vazio = o básico).
        #[serde(default)]
        modelo: String,
    },
    /// Abre um projeto.
    AbrirProjeto {
        /// Pasta.
        pasta: String,
        /// Cena.
        #[serde(default)]
        cena: Option<String>,
    },
    /// Abre outra cena do projeto.
    AbrirCena(String),
    /// Espera quadros.
    Esperar(u32),
    /// Espera segundos (de parede).
    EsperarSegundos(f32),
    /// Acrescenta uma entidade (id opcional; posição opcional = o foco do viewport).
    Adicionar {
        /// Tipo.
        tipo: TipoNovo,
        /// Id.
        #[serde(default)]
        id: Option<String>,
        /// Posição.
        #[serde(default)]
        posicao: Option<(f32, f32, f32)>,
    },
    /// Coloca um prefab da biblioteca do projeto.
    ColocarPrefab {
        /// Caminho do prefab.
        caminho: String,
        /// Id.
        #[serde(default)]
        id: Option<String>,
        /// Posição.
        #[serde(default)]
        posicao: Option<(f32, f32, f32)>,
    },
    /// Seleciona uma entidade.
    Selecionar(String),
    /// Limpa a seleção.
    LimparSelecao,
    /// Move pelo gizmo (arrasto simulado no eixo, em metros) e solta.
    Mover {
        /// Entidade.
        id: String,
        /// Deslocamento, m.
        delta: (f32, f32, f32),
    },
    /// Gira (graus em torno de x, y, z).
    Girar {
        /// Entidade.
        id: String,
        /// Graus.
        graus: (f32, f32, f32),
    },
    /// Escala (fator uniforme).
    Escalar {
        /// Entidade.
        id: String,
        /// Fator.
        fator: f32,
    },
    /// Clica (com o mouse, por eventos sintéticos) no ícone ou nas partículas da entidade no
    /// viewport: seleção pelo raio na simulação, como um clique de verdade.
    ClicarEntidade(String),
    /// Clica num ponto do viewport (fração 0..1 da largura e da altura).
    ClicarViewport(f32, f32),
    /// Clica em "Abrir a primeira fase", na faixa da cena do menu.
    ClicarPrimeiraFase,
    /// Arrasta o gizmo de mover da seleção pelo eixo dado (`x`, `y`, `z`) por N pixels, com o
    /// mouse (eventos sintéticos): a operação `Transformar` entra ao soltar.
    ArrastarGizmo {
        /// Eixo.
        eixo: String,
        /// Pixels ao longo do eixo na tela.
        pixels: f32,
    },
    /// Renomeia.
    Renomear {
        /// Entidade.
        id: String,
        /// Nome novo.
        nome: String,
    },
    /// Remove.
    Remover(String),
    /// Aplica uma operação de cena em JSON (`world::edit::SceneOp`).
    Aplicar(String),
    /// Pinta um material numa esfera.
    Pintar {
        /// Centro, m.
        centro: (f32, f32, f32),
        /// Raio, m.
        raio: f32,
        /// Material.
        material: String,
    },
    /// Desfaz.
    Desfazer,
    /// Refaz.
    Refazer,
    /// Visualização de depuração (`temperatura`, `umidade`, `tensao`, `vento`, `lod`,
    /// `nenhuma`).
    Visualizacao(String),
    /// Qualidade (`baixa`, `media`, `alta`, `ultra`, `auto`).
    Qualidade(String),
    /// Modo visual do viewport: `malhas` ou `particulas` (depuração).
    ModoVisual(String),
    /// Viewport pela câmera do editor (com transição, s).
    CameraEditor(f32),
    /// Viewport por uma câmera da cena (com transição, s).
    CameraCena {
        /// Id.
        id: String,
        /// Duração, s.
        transicao_s: f32,
    },
    /// Viewport pela câmera ativa do jogo.
    CameraAtiva,
    /// Ativa uma câmera no mundo vivo (com transição, s).
    AtivarCamera {
        /// Id.
        id: String,
        /// Duração, s.
        transicao_s: f32,
    },
    /// Projeção do editor: `3d`, `2d` (lateral) ou `superior`.
    Vista(String),
    /// Orbita a câmera do editor (graus de guinada e arfagem).
    Orbitar(f32, f32),
    /// Posiciona a câmera do editor olhando para um ponto.
    OlharPara {
        /// Posição.
        posicao: (f32, f32, f32),
        /// Alvo.
        alvo: (f32, f32, f32),
    },
    /// Enquadra a seleção.
    FocarSelecao,
    /// Toca.
    Tocar,
    /// Toca com a interface do jogo, som e controles no viewport.
    Jogar,
    /// Aperta teclas do jogo no viewport durante alguns quadros (nomes do egui: `W`, `Space`,
    /// `Escape`).
    TeclasDoJogo {
        /// Teclas, juntas.
        teclas: Vec<String>,
        /// Quadros apertadas.
        quadros: u32,
    },
    /// Para o jogo: o mundo volta ao estado da cena.
    PararJogo,
    /// Abre o jogo em outra janela, na cena que está no disco.
    JogarEmJanela,
    /// Fecha a janela do jogo.
    FecharJanelaJogo,
    /// Traz arquivos do computador para a cena, como arrastar e soltar (espera a cópia).
    SoltarArquivos {
        /// Caminhos.
        arquivos: Vec<String>,
        /// Onde entram (`None` = no foco do viewport).
        #[serde(default)]
        posicao: Option<(f32, f32, f32)>,
    },
    /// Exporta o jogo para uma pasta (espera terminar).
    ExportarJogo {
        /// Pasta de destino.
        destino: String,
        /// Gera o `.zip`.
        #[serde(default)]
        zip: bool,
    },
    /// Abre o diálogo de exportar.
    DialogoExportar,
    /// Abre a janela de atualizar materiais.
    DialogoMateriais,
    /// Pausa.
    Pausar,
    /// Avança N passos.
    AvancarPassos(u32),
    /// Volta N passos.
    VoltarNoTempo(u32),
    /// Volta até o snapshot mais antigo do anel de voltar no tempo.
    VoltarAoInicioDoAnel,
    /// Velocidade.
    Velocidade(f32),
    /// Ritmo da simulação: `adaptativo`, `fixo:<ms>` (ex.: `fixo:100`) ou `cena` (o passo da
    /// cena).
    Ritmo(String),
    /// Guarda a posição viva (transformação no mundo vivo) da entidade para conferir depois
    /// com [`Conferencia::PosicaoVivaLembrada`].
    LembrarPosicaoViva(String),
    /// Refaz o mundo vivo a partir da cena autoral.
    Reiniciar,
    /// Acelera eras.
    AcelerarEras {
        /// Anos.
        anos: f64,
        /// Snapshot ao fim.
        #[serde(default)]
        snapshot: Option<String>,
    },
    /// Abre o mundo numa era gravada da linha do tempo.
    AbrirEra(String),
    /// Salva snapshot.
    SalvarSnapshot(String),
    /// Carrega snapshot.
    CarregarSnapshot(String),
    /// Começa a gravar replay.
    GravarReplay(String),
    /// Para a gravação.
    PararGravacao,
    /// Abre um replay passo a passo.
    AbrirReplay(String),
    /// Avança N passos no replay aberto.
    AvancarReplay(u32),
    /// Mostra uma aba (`Hierarquia`, `Inspetor`, `Historico`, `Logs`, `Cameras`...).
    MostrarAba(String),
    /// Abre ou fecha a tela "Ferramentas externas".
    FerramentasExternas(bool),
    /// Abre ou fecha o assistente da primeira abertura (página dada: 0 = Blender ... 4 = resumo).
    Assistente(Option<usize>),
    /// Gera um rascunho da construção assistida por IA (espera terminar).
    ConstruirRascunho {
        /// Pedido.
        pedido: String,
        /// Só o planejador local por regras.
        #[serde(default)]
        so_regras: bool,
    },
    /// Aceita as mudanças pendentes do rascunho (uma por passo de desfazer, autor IA).
    AceitarRascunho,
    /// Analisa a fase (botão Analisar do painel Jogo) e mostra o painel.
    AnalisarFase,
    /// Roda o teste automático da fase (espera terminar).
    TestarFase {
        /// Partidas.
        partidas: usize,
        /// Tempo máximo por partida, s.
        tempo_max_s: f64,
    },
    /// Print do viewport (com gizmos e ícones).
    Print(String),
    /// Print da janela inteira.
    PrintJanela(String),
    /// Print pela captura da engine (o caminho do MCP).
    PrintCaptura {
        /// Arquivo.
        arquivo: String,
        /// Câmera (`editor`, vazio = ativa, `head:<id>`, id).
        #[serde(default)]
        camera: String,
        /// Visualização (`temperature`, `moisture`, ...).
        #[serde(default)]
        visualizacao: String,
    },
    /// Mede N capturas `editor` seguidas e confere a meta (< 1 s).
    MedirCaptura(u32),
    /// Salva a cena (vazio = o arquivo atual).
    SalvarCena(String),
    /// Confere uma condição (falha o roteiro se não valer).
    Conferir(Conferencia),
    /// Escreve no log.
    Log(String),
    /// Liga o gravador de desempenho (como Ver → Gravar desempenho).
    IniciarDesempenho,
    /// Para o gravador e exporta `.csv` e `.md` em `<projeto>/.evengia/desempenho/`.
    PararDesempenho,
    /// Sai (código 0 se nada falhou).
    Sair,
}

/// Conferências do roteiro.
#[derive(Clone, Debug, Deserialize)]
pub enum Conferencia {
    /// A entidade existe na cena autoral.
    Existe(String),
    /// A entidade não existe na cena autoral.
    NaoExiste(String),
    /// Posição x/y/z da entidade na cena autoral (com tolerância de 1 cm).
    Posicao {
        /// Entidade.
        id: String,
        /// Posição esperada.
        posicao: (f32, f32, f32),
    },
    /// A entidade saiu da posição dada (mais de 1 cm).
    Moveu {
        /// Entidade.
        id: String,
        /// Posição anterior.
        de: (f32, f32, f32),
    },
    /// Um arquivo existe no projeto.
    ArquivoExiste(String),
    /// Um arquivo não existe no projeto.
    ArquivoNaoExiste(String),
    /// A cena aberta é esta.
    CenaAberta(String),
    /// Tipo da entidade na cena autoral (`modelo`, `sprite`, `emissor`...).
    Tipo {
        /// Entidade.
        id: String,
        /// Tipo.
        tipo: String,
    },
    /// O jogo está tocando no viewport, com interface.
    JogoNoViewport(bool),
    /// A janela do jogo está aberta e respondendo.
    JanelaDoJogoAberta(bool),
    /// A entidade está selecionada (seleção principal).
    Selecionada(String),
    /// O passo atual é pelo menos este.
    PassoMinimo(u64),
    /// O passo atual é no máximo este.
    PassoMaximo(u64),
    /// Tamanho mínimo do histórico.
    HistoricoMinimo(usize),
    /// A câmera ativa do jogo.
    CameraAtiva(String),
    /// A entidade existe no mundo vivo.
    ExisteViva(String),
    /// A entidade não existe no mundo vivo.
    NaoExisteViva(String),
    /// A posição viva da entidade voltou à guardada por [`Passo::LembrarPosicaoViva`] (com
    /// tolerância de 2 cm).
    PosicaoVivaLembrada(String),
    /// A entidade viva está a pelo menos `metros` da posição guardada por
    /// [`Passo::LembrarPosicaoViva`].
    AndouDaLembrada {
        /// Entidade.
        id: String,
        /// Distância mínima, m.
        metros: f32,
    },
    /// Passo atual da simulação, ms (com tolerância de 0,05 ms).
    PassoMs(f32),
    /// Quantas mudanças do rascunho da IA estão aplicadas agora (segundo o histórico: as
    /// desfeitas com Ctrl+Z não contam).
    RascunhoAplicadas(usize),
    /// Quantas mudanças do rascunho estão pendentes (nem aplicadas nem descartadas; as
    /// desfeitas voltam a contar).
    RascunhoPendentes(usize),
}

/// Roteiro lido do arquivo.
#[derive(Clone, Debug, Deserialize)]
pub struct Roteiro {
    /// Pasta de saída dos prints (aceita `{temp}` e `{roteiro}`).
    #[serde(default)]
    pub saida: Option<String>,
    /// Continua depois de um passo que falhou (senão para e sai com erro).
    #[serde(default)]
    pub continuar_em_erro: bool,
    /// Passos.
    pub passos: Vec<Passo>,
}

/// Execução de um roteiro.
pub struct ExecutorRoteiro {
    /// Roteiro.
    pub roteiro: Roteiro,
    /// Pasta do arquivo.
    pub pasta: PathBuf,
    /// Pasta de saída.
    pub saida: PathBuf,
    /// Próximo passo.
    pub proximo: usize,
    /// Quadros a esperar.
    pub esperar_quadros: u32,
    /// Esperar até este instante.
    pub esperar_ate: Option<Instant>,
    /// Erros.
    pub erros: Vec<String>,
    /// Prints gravados.
    pub prints: Vec<PathBuf>,
    /// Tempos das capturas, ms.
    pub capturas_ms: Vec<f64>,
    /// Posições vivas guardadas por [`Passo::LembrarPosicaoViva`].
    pub lembradas: std::collections::BTreeMap<String, glam::Vec3>,
    /// Início.
    pub inicio: Instant,
    /// Terminou.
    pub terminou: bool,
}

impl ExecutorRoteiro {
    /// Lê o roteiro.
    pub fn carregar(arquivo: &Path, saida: Option<&Path>) -> anyhow::Result<Self> {
        let texto = std::fs::read_to_string(arquivo)
            .map_err(|e| anyhow::anyhow!("não foi possível ler {}: {e}", arquivo.display()))?;
        let roteiro: Roteiro = ron::from_str(&texto)
            .map_err(|e| anyhow::anyhow!("roteiro {} inválido: {e}", arquivo.display()))?;
        let pasta = arquivo
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        let mut ex = Self {
            roteiro,
            pasta,
            saida: PathBuf::new(),
            proximo: 0,
            esperar_quadros: 0,
            esperar_ate: None,
            erros: Vec::new(),
            prints: Vec::new(),
            capturas_ms: Vec::new(),
            lembradas: std::collections::BTreeMap::new(),
            inicio: Instant::now(),
            terminou: false,
        };
        ex.saida = match saida {
            Some(s) => s.to_path_buf(),
            None => match ex.roteiro.saida.clone() {
                Some(s) => PathBuf::from(ex.expandir_sem_saida(&s)),
                None => std::env::temp_dir().join("evengia-roteiro"),
            },
        };
        std::fs::create_dir_all(&ex.saida)?;
        tracing::info!(
            "roteiro {} com {} passos; saída em {}",
            arquivo.display(),
            ex.roteiro.passos.len(),
            ex.saida.display()
        );
        Ok(ex)
    }

    fn expandir_sem_saida(&self, s: &str) -> String {
        s.replace("{temp}", &std::env::temp_dir().display().to_string())
            .replace("{roteiro}", &self.pasta.display().to_string())
    }

    /// Expande `{temp}`, `{roteiro}` e `{saida}`; caminhos relativos ficam na pasta de saída.
    pub fn caminho(&self, s: &str) -> PathBuf {
        let t = self
            .expandir_sem_saida(s)
            .replace("{saida}", &self.saida.display().to_string());
        let p = PathBuf::from(t);
        if p.is_absolute() {
            p
        } else {
            self.saida.join(p)
        }
    }

    /// Registra um erro do passo atual.
    pub fn registrar_erro(&mut self, e: &str) {
        let m = format!("passo {}: {e}", self.proximo.max(1));
        tracing::error!("roteiro: {m}");
        self.erros.push(m);
    }

    /// Registra o tempo de uma captura.
    pub fn registrar_captura(&mut self, ms: f64) {
        self.capturas_ms.push(ms);
    }

    /// Esperando (quadros ou tempo).
    pub fn esperando(&mut self) -> bool {
        if self.esperar_quadros > 0 {
            self.esperar_quadros -= 1;
            return true;
        }
        if let Some(t) = self.esperar_ate {
            if Instant::now() < t {
                return true;
            }
            self.esperar_ate = None;
        }
        false
    }

    /// Próximo passo (avança o cursor).
    pub fn tirar(&mut self) -> Option<Passo> {
        let p = self.roteiro.passos.get(self.proximo).cloned();
        if p.is_some() {
            self.proximo += 1;
        }
        p
    }

    /// Deve parar por erro.
    pub fn parar_por_erro(&self) -> bool {
        !self.erros.is_empty() && !self.roteiro.continuar_em_erro
    }

    /// Resumo final.
    pub fn resumo(&self) -> String {
        let mut s = format!(
            "roteiro: {}/{} passos em {:.1} s, {} erro(s), {} print(s) em {}",
            self.proximo,
            self.roteiro.passos.len(),
            self.inicio.elapsed().as_secs_f64(),
            self.erros.len(),
            self.prints.len(),
            self.saida.display()
        );
        if !self.capturas_ms.is_empty() {
            let max = self.capturas_ms.iter().copied().fold(0.0, f64::max);
            let media = self.capturas_ms.iter().sum::<f64>() / self.capturas_ms.len() as f64;
            s.push_str(&format!(
                "; capturas: {} (média {media:.1} ms, máx {max:.1} ms, meta < 1000 ms: {})",
                self.capturas_ms.len(),
                if max < 1000.0 { "ok" } else { "FALHOU" }
            ));
        }
        for e in &self.erros {
            s.push_str(&format!("\n  erro: {e}"));
        }
        s
    }
}

// ---------------------------------------------------------------------------------------------
// Execução dos passos no editor
// ---------------------------------------------------------------------------------------------

use crate::app::EditorApp;
use crate::camera_editor::{FonteVista, ModoVista};
use crate::captura::visualizacao_por_nome;
use crate::comandos::{Comando, RecortePrint};
use crate::ecs::{Aba, Paineis};
use glam::{EulerRot, Quat, Vec3};
use world::SceneOp;

fn v3(t: (f32, f32, f32)) -> Vec3 {
    Vec3::new(t.0, t.1, t.2)
}

fn aba_por_nome(n: &str) -> Option<Aba> {
    let n = n.to_lowercase();
    Aba::ESQUERDA
        .into_iter()
        .chain(Aba::DIREITA)
        .chain(Aba::BAIXO)
        .find(|a| {
            let nome = a.nome().to_lowercase();
            nome == n || format!("{a:?}").to_lowercase() == n
        })
}

impl EditorApp {
    fn transform_autoral(&self, id: &str) -> Result<sim_core::Transform, String> {
        self.dados
            .as_ref()
            .and_then(|d| d.cena.entity(id))
            .map(|e| e.transform)
            .ok_or_else(|| format!("'{id}' não está na cena autoral"))
    }

    /// Executa um passo do roteiro.
    pub(crate) fn executar_passo(&mut self, ctx: &egui::Context, p: Passo) -> Result<(), String> {
        let caminho = |s: &str| -> std::path::PathBuf {
            self.roteiro
                .as_ref()
                .map(|r| r.caminho(s))
                .unwrap_or_else(|| s.into())
        };
        match p {
            Passo::CriarProjeto {
                pasta,
                nome,
                substituir,
                cena,
                modelo,
            } => {
                let pasta = caminho(&pasta);
                if substituir && pasta.exists() {
                    std::fs::remove_dir_all(&pasta)
                        .map_err(|e| format!("não foi possível apagar {}: {e}", pasta.display()))?;
                }
                let modelo = (!modelo.is_empty()).then_some(modelo);
                self.criar_projeto(pasta, nome, modelo, cena);
            }
            Passo::AbrirProjeto { pasta, cena } => self.abrir_projeto(caminho(&pasta), cena),
            Passo::AbrirCena(c) => self.fila.push(Comando::AbrirCena(c)),
            Passo::Esperar(n) => {
                if let Some(r) = &mut self.roteiro {
                    r.esperar_quadros = n;
                }
            }
            Passo::EsperarSegundos(s) => {
                if let Some(r) = &mut self.roteiro {
                    r.esperar_ate =
                        Some(Instant::now() + std::time::Duration::from_secs_f32(s.max(0.0)));
                }
            }
            Passo::Adicionar { tipo, id, posicao } => {
                let id = self.adicionar(tipo, id.as_deref(), posicao.map(v3))?;
                tracing::info!("roteiro: adicionada '{id}'");
            }
            Passo::ColocarPrefab {
                caminho: c,
                id,
                posicao,
            } => self.colocar_prefab(&c, id, posicao.map(v3)),
            Passo::Selecionar(id) => self.fila.push(Comando::Selecionar(vec![id])),
            Passo::LimparSelecao => self.fila.push(Comando::Selecionar(Vec::new())),
            Passo::Mover { id, delta } => {
                let mut t = self
                    .transform_gizmo(&id)
                    .ok_or(format!("'{id}' sem transformação"))?;
                t.translation += v3(delta);
                self.modelo.selecionar(vec![id.clone()]);
                self.aplicar_transform(&id, t)?;
            }
            Passo::Girar { id, graus } => {
                let mut t = self
                    .transform_gizmo(&id)
                    .ok_or(format!("'{id}' sem transformação"))?;
                let q = Quat::from_euler(
                    EulerRot::XYZ,
                    graus.0.to_radians(),
                    graus.1.to_radians(),
                    graus.2.to_radians(),
                );
                t.rotation = (q * t.rotation).normalize();
                self.aplicar_transform(&id, t)?;
            }
            Passo::Escalar { id, fator } => {
                let mut t = self.transform_autoral(&id)?;
                t.scale *= fator;
                self.aplicar_transform(&id, t)?;
            }
            Passo::ClicarEntidade(id) => {
                let no = self
                    .modelo
                    .no(&id)
                    .ok_or(format!("'{id}' não está na hierarquia"))?;
                let p = self
                    .tela_de(no.posicao)
                    .ok_or(format!("'{id}' está fora da vista"))?;
                tracing::info!(
                    "roteiro: clique em '{id}' no ponto ({:.0}, {:.0}) da janela",
                    p.x,
                    p.y
                );
                self.clique_sintetico(p);
            }
            Passo::ClicarPrimeiraFase => {
                let r = self.jogar.botao_da_fase;
                let r = r.ok_or("a faixa da cena do menu não está na tela")?;
                self.clique_sintetico(r.center());
            }
            Passo::ClicarViewport(fx, fy) => {
                let r = self.vp.rect;
                let p = r.min + egui::vec2(r.width() * fx, r.height() * fy);
                self.clique_sintetico(p);
            }
            Passo::ArrastarGizmo { eixo, pixels } => {
                let id = self
                    .modelo
                    .selecao_principal()
                    .ok_or("nada selecionado para arrastar")?;
                let t = self
                    .transform_gizmo(&id)
                    .ok_or(format!("'{id}' sem transformação"))?;
                let local = self.modelo.r::<crate::ecs::Ferramenta>().local;
                self.modelo.m::<crate::ecs::Ferramenta>().modo = crate::ecs::ModoFerramenta::Mover;
                let i = match eixo.trim() {
                    "x" => 0,
                    "y" => 1,
                    "z" => 2,
                    outro => return Err(format!("eixo '{outro}' desconhecido (x, y, z)")),
                };
                let pose = self.vp.pose.ok_or("viewport sem pose")?;
                let r = self.vp.rect;
                let tamanho = glam::Vec2::new(r.width(), r.height());
                let aspecto = self.vp.tamanho_px[0] as f32 / self.vp.tamanho_px[1].max(1) as f32;
                let g = crate::gizmo::Geometria {
                    vp: pose.view_projection(aspecto),
                    tamanho,
                    pose,
                };
                let dir = crate::gizmo::eixos(&t, local)[i];
                let l = g.comprimento(t.translation);
                let c = self.tela_de(t.translation).ok_or("gizmo fora da vista")?;
                let ponta = self
                    .tela_de(t.translation + dir * l)
                    .ok_or("gizmo fora da vista")?;
                let inicio = c + (ponta - c) * 0.6;
                let passo_tela = (ponta - c).normalized() * pixels;
                self.arrasto_sintetico(inicio, inicio + passo_tela);
            }
            Passo::Renomear { id, nome } => self.fila.push(Comando::Aplicar {
                ops: vec![SceneOp::Renomear {
                    id,
                    nome: Some(nome),
                    novo_id: None,
                }],
                selecionar: Vec::new(),
            }),
            Passo::Remover(id) => self.fila.push(Comando::Aplicar {
                ops: vec![SceneOp::RemoverEntidade { id }],
                selecionar: Vec::new(),
            }),
            Passo::Aplicar(json) => {
                let op = SceneOp::from_json(&json).map_err(|e| e.to_string())?;
                self.fila.push(Comando::Aplicar {
                    ops: vec![op],
                    selecionar: Vec::new(),
                });
            }
            Passo::Pintar {
                centro,
                raio,
                material,
            } => {
                let p = crate::ecs::Pincel {
                    material,
                    raio,
                    ..Default::default()
                };
                let op = crate::viewport::op_pintura(&p, v3(centro));
                self.fila.push(Comando::Aplicar {
                    ops: vec![op],
                    selecionar: Vec::new(),
                });
            }
            Passo::Desfazer => self.fila.push(Comando::Desfazer),
            Passo::Refazer => self.fila.push(Comando::Refazer),
            Passo::Visualizacao(v) => {
                let v =
                    visualizacao_por_nome(&v).ok_or(format!("visualização '{v}' desconhecida"))?;
                self.fila.push(Comando::Visualizacao(v));
            }
            Passo::Qualidade(q) => {
                let q = render::QualityPreset::por_nome(&q).ok_or(format!(
                    "qualidade '{q}' desconhecida (baixa, media, alta, ultra, auto)"
                ))?;
                self.fila.push(Comando::Qualidade(q));
            }
            Passo::ModoVisual(m) => {
                let m = match m.trim() {
                    "malhas" | "malha" => render::VisualMode::Malhas,
                    "particulas" | "partículas" => render::VisualMode::Particulas,
                    outro => {
                        return Err(format!(
                            "modo visual '{outro}' desconhecido (malhas, particulas)"
                        ));
                    }
                };
                self.fila.push(Comando::ModoVisual(m));
            }
            Passo::CameraEditor(d) => self.fila.push(Comando::Vista {
                fonte: FonteVista::Editor,
                transicao_s: d,
            }),
            Passo::CameraCena { id, transicao_s } => self.fila.push(Comando::Vista {
                fonte: FonteVista::Cena(id),
                transicao_s,
            }),
            Passo::CameraAtiva => self.fila.push(Comando::Vista {
                fonte: FonteVista::Ativa,
                transicao_s: self.ui.transicao_camera,
            }),
            Passo::AtivarCamera { id, transicao_s } => {
                self.fila.push(Comando::AtivarCamera { id, transicao_s })
            }
            Passo::Vista(v) => {
                let m = match v.trim() {
                    "3d" | "perspectiva" => ModoVista::Perspectiva,
                    "2d" | "lateral" => ModoVista::OrtoLateral,
                    "superior" | "topo" => ModoVista::OrtoSuperior,
                    outro => {
                        return Err(format!("vista '{outro}' desconhecida (3d, 2d, superior)"));
                    }
                };
                self.fila.push(Comando::ModoVista(m));
            }
            Passo::Orbitar(g, a) => self.camera.orbitar(g, a),
            Passo::OlharPara { posicao, alvo } => {
                self.camera.fonte = FonteVista::Editor;
                self.camera.olhar_para(v3(posicao), v3(alvo));
            }
            Passo::FocarSelecao => self.fila.push(Comando::FocarSelecao),
            Passo::Tocar => self.fila.push(Comando::Tocar),
            Passo::Jogar => {
                self.jogar.completo = true;
                self.fila.push(Comando::Tocar);
            }
            Passo::TeclasDoJogo { teclas, quadros } => {
                if self.jogar.partida.is_none() {
                    return Err("o jogo não está tocando no viewport (use Jogar antes)".into());
                }
                let teclas = teclas
                    .iter()
                    .map(|t| egui::Key::from_name(t).ok_or(format!("tecla '{t}' desconhecida")))
                    .collect::<Result<Vec<_>, _>>()?;
                let lote = |pressed| -> Vec<egui::Event> {
                    teclas
                        .iter()
                        .map(|key| egui::Event::Key {
                            key: *key,
                            physical_key: None,
                            pressed,
                            repeat: false,
                            modifiers: egui::Modifiers::NONE,
                        })
                        .collect()
                };
                self.jogar.pedir_foco = true;
                self.sinteticos.push_back(Vec::new());
                self.sinteticos.push_back(lote(true));
                self.sinteticos
                    .extend((1..quadros.max(1)).map(|_| Vec::new()));
                self.sinteticos.push_back(lote(false));
                self.sinteticos.push_back(Vec::new());
            }
            Passo::PararJogo => self.fila.push(Comando::PararJogo),
            Passo::JogarEmJanela => self.fila.push(Comando::JogarEmJanela),
            Passo::FecharJanelaJogo => self.fila.push(Comando::FecharJanelaJogo),
            Passo::SoltarArquivos { arquivos, posicao } => {
                let arquivos = arquivos.iter().map(|a| caminho(a)).collect();
                let ponto = posicao.map_or(self.vp.foco, v3);
                self.soltar_arquivos(arquivos, Some(ponto))?;
            }
            Passo::ExportarJogo { destino, zip } => {
                let destino = caminho(&destino).display().to_string();
                let nome = self
                    .sessao
                    .as_ref()
                    .map(|s| s.info.projeto.clone())
                    .unwrap_or_default();
                self.exportar(crate::exportar_jogo::Campos {
                    nome,
                    versao: "1.0.0".into(),
                    empresa: String::new(),
                    icone: String::new(),
                    destino,
                    zip,
                    substituir: true,
                    dados_na_pasta: false,
                })?;
            }
            Passo::DialogoExportar => self.dialogo_exportar(),
            Passo::DialogoMateriais => self.dialogo_materiais(),
            Passo::Pausar => self.fila.push(Comando::Pausar),
            Passo::AvancarPassos(n) => self.fila.push(Comando::Passo(n)),
            Passo::VoltarNoTempo(n) => self.fila.push(Comando::Voltar(n)),
            Passo::VoltarAoInicioDoAnel => {
                let s = self.sessao.as_ref().ok_or("nenhum projeto aberto")?;
                let min = s
                    .handle
                    .with(|e| e.rewind_steps().first().copied())
                    .ok_or("o anel de voltar no tempo está vazio")?;
                tracing::info!("roteiro: voltando ao início do anel (passo {min})");
                self.fila.push(Comando::VoltarAte(min));
            }
            Passo::Velocidade(v) => self.fila.push(Comando::Velocidade(v)),
            Passo::Ritmo(r) => {
                let r = crate::paineis::linha_tempo::ritmo_por_nome(&r).ok_or(format!(
                    "ritmo '{r}' desconhecido (adaptativo, fixo:<ms>, cena)"
                ))?;
                self.fila.push(Comando::Ritmo(r));
            }
            Passo::LembrarPosicaoViva(id) => {
                let p = self.posicao_viva(&id)?;
                tracing::info!(
                    "roteiro: posição viva de '{id}' = ({:.3}, {:.3}, {:.3})",
                    p.x,
                    p.y,
                    p.z
                );
                if let Some(r) = &mut self.roteiro {
                    r.lembradas.insert(id, p);
                }
            }
            Passo::Reiniciar => self.fila.push(Comando::Reiniciar),
            Passo::AcelerarEras { anos, snapshot } => {
                self.fila.push(Comando::AcelerarEras { anos, snapshot })
            }
            Passo::AbrirEra(n) => self.fila.push(Comando::AbrirEra(n)),
            Passo::SalvarSnapshot(n) => self.fila.push(Comando::SalvarSnapshot(n)),
            Passo::CarregarSnapshot(n) => self.fila.push(Comando::CarregarSnapshot(n)),
            Passo::GravarReplay(n) => self.fila.push(Comando::GravarReplay(n)),
            Passo::PararGravacao => self.fila.push(Comando::PararGravacao),
            Passo::AbrirReplay(c) => {
                let p = match &self.sessao {
                    Some(s) if !std::path::Path::new(&c).is_absolute() && !c.contains('{') => s
                        .handle
                        .with(|e| e.replay_path(&c))
                        .map_err(|e| e.to_string())?,
                    _ => caminho(&c),
                };
                self.fila.push(Comando::AbrirReplay(p));
            }
            Passo::AvancarReplay(n) => self.fila.push(Comando::AvancarReplay(n)),
            Passo::MostrarAba(n) => {
                let a = aba_por_nome(&n).ok_or(format!("aba '{n}' desconhecida"))?;
                self.modelo.m::<Paineis>().mostrar(a);
            }
            Passo::FerramentasExternas(b) => {
                self.ferramentas.tela_aberta = b;
                if b {
                    // só mostra os comandos de registro (roteiros nunca os rodam)
                    for c in self.ferramentas.comandos_de_registro() {
                        tracing::info!("roteiro: registro: {c}");
                    }
                }
            }
            Passo::Assistente(p) => self.ferramentas.abrir_assistente(p),
            Passo::ConstruirRascunho { pedido, so_regras } => {
                self.ia.pedido = pedido;
                self.ia.so_regras = so_regras;
                self.iniciar_construcao()?;
                self.modelo.m::<Paineis>().mostrar(Aba::Construcao);
            }
            Passo::AceitarRascunho => {
                let n = self.aceitar_pendentes()?;
                tracing::info!("roteiro: {n} mudança(s) do rascunho aceitas");
            }
            Passo::AnalisarFase => {
                if !self.analisar_fase() {
                    return Err("nenhum projeto aberto".into());
                }
                self.modelo.m::<Paineis>().mostrar(Aba::Jogo);
            }
            Passo::TestarFase {
                partidas,
                tempo_max_s,
            } => {
                self.ia.partidas = partidas;
                self.ia.tempo_max_s = tempo_max_s;
                self.ia.fios = 4;
                self.iniciar_playtest()?;
                self.modelo.m::<Paineis>().mostrar(Aba::Playtest);
            }
            Passo::Print(a) => self.fila.push(Comando::Print {
                arquivo: caminho(&a),
                recorte: RecortePrint::Viewport,
            }),
            Passo::PrintJanela(a) => self.fila.push(Comando::Print {
                arquivo: caminho(&a),
                recorte: RecortePrint::Janela,
            }),
            Passo::PrintCaptura {
                arquivo,
                camera,
                visualizacao,
            } => self.fila.push(Comando::PrintCaptura {
                arquivo: caminho(&arquivo),
                camera,
                visualizacao,
            }),
            Passo::MedirCaptura(n) => {
                for i in 0..n.max(1) {
                    self.fila.push(Comando::PrintCaptura {
                        arquivo: caminho(&format!("medida_captura_{i}.png")),
                        camera: "editor".into(),
                        visualizacao: String::new(),
                    });
                }
            }
            Passo::SalvarCena(c) => self.fila.push(Comando::SalvarCena(c)),
            Passo::Conferir(c) => self.conferir(c)?,
            Passo::Log(m) => tracing::info!("roteiro: {m}"),
            Passo::IniciarDesempenho => {
                if self.desempenho.is_none() {
                    self.alternar_desempenho();
                }
            }
            Passo::PararDesempenho => {
                if self.desempenho.is_some() {
                    self.alternar_desempenho();
                }
            }
            Passo::Sair => self.terminar_roteiro_publico(ctx),
        }
        Ok(())
    }

    /// Posição viva (transformação no mundo vivo) de uma entidade.
    fn posicao_viva(&self, id: &str) -> Result<Vec3, String> {
        let s = self.sessao.as_ref().ok_or("nenhum projeto aberto")?;
        s.handle
            .with(|e| e.world().entity(id).map(|x| x.transform.translation))
            .ok_or(format!("'{id}' não está no mundo vivo"))
    }

    fn conferir(&mut self, c: Conferencia) -> Result<(), String> {
        let viva = |id: &str| {
            self.sessao
                .as_ref()
                .is_some_and(|s| s.handle.with(|e| e.world().entity(id).is_some()))
        };
        let (existe_viva, nao_existe_viva) = match &c {
            Conferencia::ExisteViva(id) => (viva(id), false),
            Conferencia::NaoExisteViva(id) => (false, !viva(id)),
            _ => (false, false),
        };
        let lembrada = match &c {
            Conferencia::PosicaoVivaLembrada(id) | Conferencia::AndouDaLembrada { id, .. } => {
                let agora = self.posicao_viva(id)?;
                let antes = self
                    .roteiro
                    .as_ref()
                    .and_then(|r| r.lembradas.get(id).copied())
                    .ok_or(format!("a posição viva de '{id}' não foi guardada"))?;
                tracing::info!(
                    "roteiro: posição viva de '{id}' = ({:.3}, {:.3}, {:.3}), guardada ({:.3}, {:.3}, {:.3})",
                    agora.x,
                    agora.y,
                    agora.z,
                    antes.x,
                    antes.y,
                    antes.z
                );
                match &c {
                    Conferencia::AndouDaLembrada { metros, .. } => agora.distance(antes) >= *metros,
                    _ => agora.distance(antes) < 0.02,
                }
            }
            _ => false,
        };
        let rascunho = self.mudancas_aplicadas().len();
        let pendentes = self.ia.rascunho.as_ref().map_or(0, |r| {
            let aplicadas = self.mudancas_aplicadas();
            (0..r.operacoes.len())
                .filter(|i| !aplicadas.contains(i) && r.operacoes[*i].aceita != Some(false))
                .count()
        });
        let d = self.dados.as_ref().ok_or("nenhum projeto aberto")?;
        // o passo escolhido vale na hora; o painel publicado o mostra um pouco depois
        let dt = self
            .sessao
            .as_ref()
            .map_or(0.0, |s| s.handle.with(|e| e.dt()));
        let ok = match &c {
            Conferencia::Existe(id) => d.cena.entity(id).is_some(),
            Conferencia::NaoExiste(id) => d.cena.entity(id).is_none(),
            Conferencia::Posicao { id, posicao } => {
                let t = self
                    .transform_gizmo(id)
                    .ok_or(format!("'{id}' não está na cena autoral"))?;
                t.translation.distance(v3(*posicao)) < 0.01
            }
            Conferencia::Moveu { id, de } => {
                let t = self
                    .transform_gizmo(id)
                    .ok_or(format!("'{id}' não está na cena autoral"))?;
                tracing::info!(
                    "roteiro: '{id}' está em ({:.3}, {:.3}, {:.3})",
                    t.translation.x,
                    t.translation.y,
                    t.translation.z
                );
                t.translation.distance(v3(*de)) > 0.01
            }
            Conferencia::ArquivoExiste(a) => self.cadastro.absoluto(a).is_some(),
            Conferencia::ArquivoNaoExiste(a) => self.cadastro.absoluto(a).is_none(),
            Conferencia::CenaAberta(c) => d.cena_caminho.replace('\\', "/") == *c,
            Conferencia::Tipo { id, tipo } => {
                d.cena.entity(id).is_some_and(|e| e.kind.name() == tipo)
            }
            Conferencia::JogoNoViewport(sim) => self.jogar.partida.is_some() == *sim,
            Conferencia::JanelaDoJogoAberta(sim) => {
                let aberta = self.janela_jogo.as_ref().is_some_and(|j| {
                    j.viva() && j.retrato().fase == crate::janela_jogo::Fase::Aberta
                });
                aberta == *sim
            }
            Conferencia::Selecionada(id) => {
                self.modelo.selecao_principal().as_deref() == Some(id.as_str())
            }
            Conferencia::PassoMinimo(p) => d.passo >= *p,
            Conferencia::PassoMaximo(p) => d.passo <= *p,
            Conferencia::HistoricoMinimo(n) => d.historico.len() >= *n,
            Conferencia::CameraAtiva(id) => d.camera_ativa.as_deref() == Some(id.as_str()),
            Conferencia::ExisteViva(_) => existe_viva,
            Conferencia::NaoExisteViva(_) => nao_existe_viva,
            Conferencia::PosicaoVivaLembrada(_) | Conferencia::AndouDaLembrada { .. } => lembrada,
            Conferencia::PassoMs(ms) => (dt * 1000.0 - *ms as f64).abs() < 0.05,
            Conferencia::RascunhoAplicadas(n) => rascunho == *n,
            Conferencia::RascunhoPendentes(n) => pendentes == *n,
        };
        let estado = format!(
            "passo {}, {} entidades, histórico {}, rascunho: {rascunho} aplicada(s), {pendentes} pendente(s)",
            d.passo,
            d.cena.entidades.len(),
            d.historico.len()
        );
        if ok {
            tracing::info!("roteiro: conferido {c:?} ({estado})");
            Ok(())
        } else {
            Err(format!("conferência falhou: {c:?} ({estado})"))
        }
    }
}

impl EditorApp {
    /// Ponto da tela (pontos do egui) de uma posição do mundo no viewport.
    fn tela_de(&self, p: Vec3) -> Option<egui::Pos2> {
        let pose = self.vp.pose?;
        let r = self.vp.rect;
        let aspecto = self.vp.tamanho_px[0] as f32 / self.vp.tamanho_px[1].max(1) as f32;
        let v = crate::camera_editor::projetar(
            &pose.view_projection(aspecto),
            p,
            glam::Vec2::new(r.width(), r.height()),
        )?;
        let q = r.min + egui::vec2(v.x, v.y);
        r.contains(q).then_some(q)
    }

    /// Clique com o botão esquerdo (mover, apertar, soltar em quadros seguidos).
    fn clique_sintetico(&mut self, p: egui::Pos2) {
        let botao = |pressed| egui::Event::PointerButton {
            pos: p,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.sinteticos
            .push_back(vec![egui::Event::PointerMoved(p)]);
        self.sinteticos.push_back(vec![botao(true)]);
        self.sinteticos.push_back(vec![botao(false)]);
        self.sinteticos.push_back(Vec::new());
    }

    /// Arrasto com o botão esquerdo de `de` até `para`, em vários quadros.
    fn arrasto_sintetico(&mut self, de: egui::Pos2, para: egui::Pos2) {
        let botao = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.sinteticos
            .push_back(vec![egui::Event::PointerMoved(de)]);
        self.sinteticos.push_back(Vec::new());
        self.sinteticos.push_back(vec![botao(de, true)]);
        let n = 12;
        for k in 1..=n {
            let p = de + (para - de) * (k as f32 / n as f32);
            self.sinteticos
                .push_back(vec![egui::Event::PointerMoved(p)]);
        }
        self.sinteticos.push_back(vec![botao(para, false)]);
        self.sinteticos.push_back(Vec::new());
        self.sinteticos.push_back(Vec::new());
    }
}
