//! Abre o jogo numa thread própria (dados do jogo exportado, projeto, engine, API e scripts),
//! com o andamento para a tela de carregamento.

use crate::args::Args;
use crate::captura::CapturaRuntime;
use crate::carregamento::ArteLida;
use crate::exportado::JogoExportado;
use crate::leitura::DadosFase;
use crate::observador::{Lote, Observador};
use api::{EngineConfig, EngineHandle, EngineMode, GrpcServer, ScriptHostMode, ServerConfig};
use crossbeam_channel::{Receiver, TryRecvError};
use sim_core::gpu::Contexto;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use world::project::linguagem::{Linguagem, arquivos_de_script, linguagem_dos_scripts};

/// Andamento da abertura.
#[derive(Clone, Debug, Default)]
pub struct Andamento {
    /// Fração, 0..1.
    pub fracao: f32,
    /// O que está fazendo.
    pub etapa: String,
    /// Imagem e dicas do projeto, para a tela; vale a partir de "Montando o mundo".
    pub arte: ArteLida,
}

/// Jogo aberto.
pub struct Aberto {
    /// Engine.
    pub handle: EngineHandle,
    /// API gRPC.
    pub servidor: Option<GrpcServer>,
    /// Adaptador do ModBridge.
    pub modbridge: Option<api::ModBridgeServer>,
    /// Projeto.
    pub projeto: world::Project,
    /// Cena em que o jogo começa.
    pub cena_inicial: String,
    /// O jogo tem scripts e eles não estão rodando: por quê, para mostrar na tela.
    pub sem_scripts: Option<String>,
    /// Eventos de cada passo para o áudio.
    pub sons: Receiver<Lote>,
    /// Estado da cena inicial.
    pub fase: DadosFase,
    /// Render, já com os programas da placa prontos.
    pub renderer: Box<render::Renderer>,
}

/// Abertura em andamento.
pub struct Abertura {
    rx: Receiver<Result<Aberto, String>>,
    andamento: Arc<Mutex<Andamento>>,
    cancelar: Arc<AtomicBool>,
    inicio: Instant,
}

impl std::fmt::Debug for Abertura {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Abertura")
            .field("andamento", &self.andamento())
            .finish_non_exhaustive()
    }
}

/// Texto de um pânico.
pub fn texto_do_panico(p: &(dyn std::any::Any + Send)) -> String {
    p.downcast_ref::<String>()
        .cloned()
        .or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string()))
        .unwrap_or_else(|| "falha interna".into())
}

impl Abertura {
    /// Começa a abrir.
    pub fn comecar(args: Args, exportado: Option<JogoExportado>, gpu: Arc<Contexto>) -> Self {
        let (tx, rx) = crossbeam_channel::bounded(1);
        let andamento = Arc::new(Mutex::new(Andamento::default()));
        let cancelar = Arc::new(AtomicBool::new(false));
        let (a, c, tx_erro) = (andamento.clone(), cancelar.clone(), tx.clone());
        let inicio = Instant::now();
        let r = std::thread::Builder::new()
            .name("evengia-abertura".into())
            .spawn(move || {
                // uma mensagem por etapa no log; a extração avisa muitas vezes
                let etapa = |fracao: f32, etapa: &str| {
                    if c.load(Ordering::SeqCst) {
                        return Err("abertura cancelada".to_string());
                    }
                    if let Ok(mut g) = a.lock() {
                        if g.etapa != etapa {
                            let s = inicio.elapsed().as_secs_f32();
                            tracing::info!("abertura: {etapa} (aos {s:.1} s)");
                        }
                        g.fracao = fracao;
                        g.etapa = etapa.into();
                    }
                    Ok(())
                };
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let arte = |lida| {
                        if let Ok(mut g) = a.lock() {
                            g.arte = lida;
                        }
                    };
                    abrir(&args, exportado.as_ref(), gpu, &c, &etapa, &arte)
                }))
                .unwrap_or_else(|p| Err(texto_do_panico(&*p)));
                // cancelada depois de aberta: `Aberto` cai aqui e fecha a engine
                if !c.load(Ordering::SeqCst) {
                    let _ = tx.send(r);
                }
            });
        if let Err(e) = r {
            let _ = tx_erro.send(Err(format!("thread de abertura: {e}")));
        }
        Self {
            rx,
            andamento,
            cancelar,
            inicio,
        }
    }

    /// Andamento.
    pub fn andamento(&self) -> Andamento {
        self.andamento.lock().map(|g| g.clone()).unwrap_or_default()
    }

    /// Quando começou a abrir.
    pub fn inicio(&self) -> Instant {
        self.inicio
    }

    /// Há quanto tempo está abrindo, s.
    pub fn segundos(&self) -> f64 {
        self.inicio.elapsed().as_secs_f64()
    }

    /// Terminou?
    pub fn resultado(&self) -> Option<Result<Aberto, String>> {
        match self.rx.try_recv() {
            Ok(r) => Some(r),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err("a abertura foi interrompida".into())),
        }
    }

    /// Desiste (a janela fechou): dá um tempo curto para a thread fechar o que abriu.
    pub fn cancelar(&self) {
        self.cancelar.store(true, Ordering::SeqCst);
        if let Ok(Ok(a)) = self.rx.recv_timeout(Duration::from_secs(2)) {
            a.handle.shutdown();
        }
    }
}

fn subir_servidor(handle: &EngineHandle, args: &Args) -> Option<GrpcServer> {
    let cfg = match args.porta {
        Some(p) => ServerConfig::with_port(p),
        None => ServerConfig::from_env().unwrap_or_else(|e| {
            tracing::warn!("EVENGIA_API inválido ({e}); usando a porta padrão");
            ServerConfig::default()
        }),
    };
    let mut livre = cfg.clone();
    livre.endereco.set_port(0);
    match GrpcServer::start(handle.clone(), cfg.clone()) {
        Ok(s) => return Some(s),
        // normal com o editor aberto: não é problema do jogo
        Err(e) => tracing::info!(
            "API gRPC em {} indisponível ({e}); tentando uma porta livre",
            cfg.endereco
        ),
    }
    match GrpcServer::start(handle.clone(), livre) {
        Ok(s) => Some(s),
        Err(e) => {
            tracing::error!("API gRPC não subiu ({e}): sem ferramentas");
            handle.iniciar_scripts(None);
            None
        }
    }
}

/// Espera pela primeira carga dos scripts antes de o jogo começar.
const ESPERA_SCRIPTS: Duration = Duration::from_secs(30);

/// Lê do disco, em segundo plano e ainda na tela de carregamento, o que o jogo usaria aos poucos: o executável e as
/// bibliotecas do host C#. Sem isso, com o disco ocupado, a primeira visita a cada parte para o passo.
fn antecipar_leitura(scripts: Option<PathBuf>) {
    let r = std::thread::Builder::new()
        .name("evengia-antecipa".into())
        .spawn(move || {
            let t = Instant::now();
            let mut arquivos: Vec<PathBuf> = std::env::current_exe().into_iter().collect();
            let host = scripts.or_else(|| {
                api::scripts::find_script_host().and_then(|p| p.parent().map(PathBuf::from))
            });
            if let Some(pasta) = host
                && let Ok(itens) = std::fs::read_dir(pasta)
            {
                arquivos.extend(
                    itens
                        .flatten()
                        .map(|e| e.path())
                        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("dll"))),
                );
            }
            let mut bytes = 0;
            let mut bloco = vec![0u8; 1 << 20];
            for a in arquivos {
                let Ok(mut f) = std::fs::File::open(&a) else {
                    continue;
                };
                while let Ok(n) = std::io::Read::read(&mut f, &mut bloco)
                    && n > 0
                {
                    bytes += n;
                }
            }
            tracing::info!(
                "leitura antecipada: {} MB em {:.1} s",
                bytes >> 20,
                t.elapsed().as_secs_f64()
            );
        });
    if let Err(e) = r {
        tracing::debug!("leitura antecipada: {e}");
    }
}

/// O texto de uma cena ou de um prefab tem árvore do gerador: `tipo: "arvore"`, ou um spec `Arvore`.
fn tem_arvore(texto: &str) -> bool {
    let nomes = ["\"arvore\"", "\"arvore_cenario\"", "\"mata\""];
    let gerador = (nomes.iter().flat_map(|n| texto.match_indices(n))).any(|(k, _)| {
        let antes = texto[..k].trim_end().strip_suffix(':');
        antes.is_some_and(|a| a.trim_end().trim_end_matches('"').ends_with("tipo"))
    });
    gerador || texto.contains("Arvore(") || texto.contains("\"Arvore\"")
}

/// Desenha as texturas das árvores enquanto a cena é lida, se alguma cena ou prefab do projeto tem árvore. Os
/// scripts não são olhados: a árvore que só eles criam desenha as texturas quando aparece.
fn antecipar_arvores(projeto: &world::Project, cena: &str) {
    let (projeto, cena) = (projeto.clone(), cena.to_string());
    let r = std::thread::Builder::new()
        .name("evengia-arvores".into())
        .spawn(move || {
            let tem = |a: &String| {
                std::fs::read_to_string(projeto.raiz.join(a)).is_ok_and(|t| tem_arvore(&t))
            };
            // a cena que vai abrir, e só depois as outras
            let achou = Some(cena).filter(tem).or_else(|| {
                let mut outros = projeto.scenes().into_iter().chain(projeto.prefabs());
                outros.find(tem)
            });
            if let Some(a) = achou {
                let t = Instant::now();
                let texto = std::fs::read_to_string(projeto.raiz.join(&a)).unwrap_or_default();
                render::preparar_arvores(&render::especies_citadas(&texto));
                tracing::info!("texturas das árvores ({a}): {} ms", t.elapsed().as_millis());
            }
        });
    if let Err(e) = r {
        tracing::debug!("texturas das árvores: {e}");
    }
}

/// Por que os scripts do jogo não estão rodando (`None` = estão). Erro no código deles não entra aqui: tem
/// aviso próprio, com arquivo e linha.
fn motivo_sem_scripts(e: &api::Engine, carregaram: bool, exportado: bool) -> Option<String> {
    if !carregaram {
        return Some(format!(
            "Os scripts do jogo não carregaram em {} segundos. O jogo começa sem eles, e eles entram assim que \
             ficarem prontos.",
            ESPERA_SCRIPTS.as_secs()
        ));
    }
    if e.scripts_no_processo() || e.script_host_pid().is_some() {
        return None;
    }
    let s = e.script_status();
    let causa = s.diagnosticos.first().map(|d| d.mensagem.as_str());
    Some(texto_sem_scripts(causa, exportado))
}

/// O aviso é para quem joga: o que falta e o que fazer. O detalhe técnico vai para o log, e continua no estado dos
/// scripts, que é o que o painel de erros do Studio mostra.
fn texto_sem_scripts(causa: Option<&str>, exportado: bool) -> String {
    let causa = causa.unwrap_or("sem motivo informado");
    tracing::error!("os scripts do jogo não estão rodando: {causa}");
    // as mensagens de `scripts` e de `api` para o host que não foi achado
    if exportado {
        "Uma parte deste jogo não foi encontrada, e sem ela ele não funciona direito.\n\
         Baixe ou copie a pasta do jogo inteira de novo."
            .into()
    } else if causa.starts_with("host de scripts") {
        "Os scripts deste jogo não estão rodando: falta a pasta do C# (evengia-scripthost.dll) ao lado do programa.\n\
         O jogo abre sem eles. Baixe a Evengia ou copie a pasta do jogo inteira de novo."
            .into()
    } else {
        format!(
            "Os scripts deste jogo não estão rodando, e sem eles parte do jogo não funciona.\n{causa}"
        )
    }
}

/// Lua e TypeScript vão no pacote do jogo, em `scripts/`.
fn projeto_com_scripts(p: &world::Project) -> bool {
    matches!(linguagem_dos_scripts(p), Ok(Some(l)) if l != Linguagem::CSharp)
}

fn abrir(
    args: &Args,
    exportado: Option<&JogoExportado>,
    gpu: Arc<Contexto>,
    cancelar: &AtomicBool,
    etapa: &(dyn Fn(f32, &str) -> Result<(), String> + Sync),
    arte: &dyn Fn(ArteLida),
) -> Result<Aberto, String> {
    // os programas da placa levam segundos e não dependem do projeto
    let g = gpu.clone();
    let render = std::thread::Builder::new()
        .name("evengia-render".into())
        .spawn(move || {
            let t = Instant::now();
            let r = Box::new(crate::visao::Visao::renderer(&g));
            tracing::info!("render pronto em {:.1} s", t.elapsed().as_secs_f32());
            r
        })
        .map_err(|e| format!("thread do render: {e}"))?;
    let raiz: PathBuf = match exportado {
        Some(j) => {
            etapa(0.02, "Conferindo os dados do jogo")?;
            let ac = exportar::Acompanhar {
                progresso: &|p| {
                    // o cancelamento chega por `cancelar`
                    let _ = etapa(0.02 + 0.08 * p.fracao, &p.etapa);
                },
                cancelar,
            };
            j.manifesto
                .preparar_dados(&j.instalado_em, &ac)
                .map_err(|e| e.to_string())?
        }
        None => args.projeto.clone(),
    };
    etapa(0.1, "Lendo o projeto")?;
    let (projeto, avisos) = world::Project::open(&raiz)
        .map_err(|e| format!("abrir o projeto {}: {e}", raiz.display()))?;
    for a in &avisos {
        tracing::warn!("projeto: {a:?}");
    }
    let cena_inicial = args
        .cena
        .as_ref()
        .unwrap_or(&projeto.manifesto.cena_inicial)
        .replace('\\', "/");
    crate::versoes::conferir_cena(&projeto, &cena_inicial)?;
    antecipar_arvores(&projeto, &cena_inicial);
    let (tx_sons, sons) = Observador::canal();
    let mut cfg = EngineConfig::new(&raiz, EngineMode::Runtime).with_scene(&cena_inicial);
    cfg.tocando = Some(false);
    cfg.ritmo = args.ritmo().map_err(|e| e.to_string())?;
    // extensões extras (também nos mundos refeitos): eventos para o áudio e as políticas
    // ONNX dos corpos com controlador `ia:<arquivo.onnx>`
    cfg = cfg
        .with_extension_factory(Observador::fabrica(tx_sons))
        .with_extension_factory(agents::politicas::fabrica());
    cfg.captura = Some(Box::new(CapturaRuntime::new(gpu, raiz.clone())));
    // os scripts compilados do jogo exportado ficam com o executável
    let scripts_do_jogo = exportado
        .and_then(|j| j.manifesto.scripts_em(&j.instalado_em))
        .transpose()
        .map_err(|e| e.to_string())?;
    cfg.scripts = if args.sem_scripts {
        ScriptHostMode::Off
    } else {
        ScriptHostMode::Auto
    };
    arte(ArteLida::do_projeto(&raiz));
    etapa(0.2, "Montando o mundo")?;
    let handle = EngineHandle::open(cfg).map_err(|e| format!("abrir a engine: {e}"))?;
    if let Some(r) = handle.with(|e| agents::politicas::resumo(e.world())) {
        tracing::info!("políticas ONNX: {r}");
    }
    antecipar_leitura(scripts_do_jogo.as_ref().map(|(_, p)| p.clone()));
    etapa(0.85, "Ligando os scripts")?;
    // o jogo exportado não abre porta nenhuma: os scripts rodam aqui dentro
    let servidor = match exportado {
        None => subir_servidor(&handle, args),
        Some(_) => {
            if let Some((_, pasta)) = &scripts_do_jogo {
                handle.iniciar_scripts(Some(pasta));
            } else if projeto_com_scripts(&projeto) {
                handle.iniciar_scripts(None);
            }
            None
        }
    };
    // o jogo começa já com os scripts; um erro de código deles fica no log e na tela, e o jogo abre
    let carregaram = handle.esperar_scripts(ESPERA_SCRIPTS);
    let esperados = !args.sem_scripts
        && (scripts_do_jogo.is_some() || !arquivos_de_script(&raiz.join("scripts")).is_empty());
    let sem_scripts = esperados
        .then(|| handle.with(|e| motivo_sem_scripts(e, carregaram, exportado.is_some())))
        .flatten();
    // adaptador do ModBridge (opção, variável ou projeto); nunca no jogo exportado
    let modbridge = if exportado.is_some() {
        None
    } else {
        api::modbridge::start_requested(
            &handle,
            args.modbridge.as_deref(),
            Some(&projeto.manifesto.configuracoes),
            servidor.as_ref().map(|s| s.uri()),
        )
        .unwrap_or_else(|e| {
            tracing::warn!("{e}");
            None
        })
    };
    etapa(0.95, "Preparando a interface")?;
    let fase = handle.with(DadosFase::ler);
    let renderer = render.join().map_err(|p| texto_do_panico(&*p))?;
    Ok(Aberto {
        renderer,
        handle,
        servidor,
        modbridge,
        projeto,
        cena_inicial,
        sem_scripts,
        sons,
        fase,
    })
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn aviso_de_scripts_fala_com_quem_joga() {
        let falta =
            "host de scripts C# (evengia-scripthost.dll) não encontrado: compile scripting/";
        for t in [
            texto_sem_scripts(Some(falta), false),
            texto_sem_scripts(Some("duas linguagens"), true),
            texto_sem_scripts(None, true),
        ] {
            assert!(t.contains("copie a pasta do jogo inteira") && !t.contains("scripting"));
        }
        // no projeto aberto, um erro do próprio projeto continua dito na tela
        assert!(texto_sem_scripts(Some("duas linguagens"), false).contains("duas linguagens"));
    }

    #[test]
    fn acha_arvore_na_cena_e_nao_em_nome_parecido() {
        for t in [
            r#"kind: Gerador(tipo: "arvore", params: {})"#,
            r#"kind: Gerador(tipo : "arvore")"#,
            r#"{"tipo": "arvore"}"#,
            r#"kind: Gerador(tipo: "arvore_cenario", params: {})"#,
            r#"kind: Gerador(tipo: "mata", params: {})"#,
            r#"params: {"Arvore": {"especie": "Pinheiro"}}"#,
            "Arvore((especie: Pinheiro))",
        ] {
            assert!(tem_arvore(t), "{t}");
        }
        for t in [
            "",
            r#"prefab: "arvore""#,
            r#"tags: ["arvore"]"#,
            r#"tipo: "rocha""#,
            r#"nome: "Árvore""#,
        ] {
            assert!(!tem_arvore(t), "{t}");
        }
        let exemplo = |p: &str| {
            let raiz = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
            std::fs::read_to_string(raiz.join(p)).expect(p)
        };
        assert!(tem_arvore(&exemplo(
            "exemplos/mundo-aberto/cenas/mundo.scene.ron"
        )));
        assert!(tem_arvore(&exemplo(
            "exemplos/eras/cenas/vale_das_eras.scene.ron"
        )));
        let sem = "exemplos/humano/cenas/humano.scene.ron";
        assert!(!tem_arvore(&exemplo(sem)));
    }
}
