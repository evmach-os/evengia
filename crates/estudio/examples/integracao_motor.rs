//! Integração com o motor-llm de verdade, só com modelo deste computador. Abre o motor dado, faz um
//! dos blocos e o fecha no fim. Recusa seguir se o motor aceitar modelos online.
//!
//! ```text
//! integracao_motor <bloco> <motor.exe> [argumentos do motor...]
//! ```
//!
//! Blocos: `basico`, `imagem`, `cancelar`, `queda`, `reserva`, `ferramentas`, `listar` e `baixar` (`ID` e
//! `FUNCAO`; só modelo de geração e sem licença a aceitar) e `chamadas` (ferramentas do MCP, ver
//! `chamadas`), `catalogo`, `suite` (cada ferramenta pedida em português, ver `suite`) e `guiado` (um
//! jogo inteiro a partir de `PEDIDO`). `MODELO` escolhe o modelo de texto. O endereço vem de `MOTORLLM_ENDERECO`.

use api::{EngineConfig, EngineHandle, EngineMode, ScriptHostMode};
use estudio::{
    Agente, Config, ControleTurno, DesfazerEngine, EstadoItem, Missao, Modo, Partes, Tela,
    TipoItem, fiscal_do_projeto,
};
use mcp::{Catalogo, Consentimento, EngineToolsProvider, McpConfig, McpServer};
use motor::{
    Abertura, Contexto, ErroMotor, EventoConversa, Funcao, Imagem, Mensagem, Motor, OpcoesConversa,
    PedidoReserva,
};
use serde_json::{Value, json};
use std::error::Error;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

type R<T> = Result<T, Box<dyn Error>>;

/// O motor aberto por este programa. Soltar fecha.
struct Processo {
    exe: String,
    args: Vec<String>,
    filho: Child,
}

impl Processo {
    fn abrir(exe: &str, args: &[String]) -> R<Self> {
        let filho = Command::new(exe)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        Ok(Self {
            exe: exe.into(),
            args: args.to_vec(),
            filho,
        })
    }

    fn matar(&mut self) {
        let _ = self.filho.kill();
        let _ = self.filho.wait();
    }

    fn reabrir(&mut self) -> R<()> {
        self.filho = Self::abrir(&self.exe, &self.args)?.filho;
        Ok(())
    }
}

/// `Child` não fecha ao soltar; isto fecha, inclusive em erro.
struct Guarda(Arc<Mutex<Processo>>);

impl Drop for Guarda {
    fn drop(&mut self) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).matar();
    }
}

async fn esperar(motor: &Motor) -> R<()> {
    let inicio = Instant::now();
    loop {
        match motor.estado().await {
            Ok(e) => {
                println!(
                    "motor-llm {} protocolo {} em {} ({:.1} s)",
                    e.versao_motor,
                    e.versao_protocolo,
                    motor.endereco().unwrap_or_default(),
                    inicio.elapsed().as_secs_f64()
                );
                return Ok(());
            }
            Err(e) if inicio.elapsed() > Duration::from_secs(40) => return Err(e.into()),
            Err(_) => tokio::time::sleep(Duration::from_millis(300)).await,
        }
    }
}

fn abertura(sistema: &str, max_tokens: u32) -> Abertura {
    Abertura {
        nome: "integracao".into(),
        sistema: sistema.into(),
        opcoes: OpcoesConversa {
            max_tokens,
            temperatura: Some(0.0),
            ..Default::default()
        },
        ..Default::default()
    }
}

/// Conta os pedaços e guarda quando veio o primeiro.
#[derive(Default)]
struct Fluxo {
    pedacos: AtomicU32,
    primeiro: Mutex<Option<Instant>>,
    outros: Mutex<Vec<String>>,
}

impl Fluxo {
    fn ouvir(&self, e: EventoConversa) {
        match e {
            EventoConversa::Texto(_) | EventoConversa::Pensamento(_) => {
                self.pedacos.fetch_add(1, Ordering::Relaxed);
                self.primeiro.lock().unwrap().get_or_insert(Instant::now());
            }
            e => self.outros.lock().unwrap().push(format!("{e:?}")),
        }
    }
}

async fn dizer(s: &mut motor::Sessao, m: Mensagem, ctx: &Contexto) -> Result<String, ErroMotor> {
    let f = Fluxo::default();
    let inicio = Instant::now();
    let r = s.enviar(vec![m], ctx, &|e| f.ouvir(e)).await;
    for o in f.outros.lock().unwrap().iter() {
        println!("  evento: {o}");
    }
    let r = r?;
    let primeiro = f
        .primeiro
        .lock()
        .unwrap()
        .map_or(0, |t| (t - inicio).as_millis());
    println!(
        "  {} pedaços, primeiro em {primeiro} ms, total {} ms · {} · {} · {:?} · {:?}\n  > {}",
        f.pedacos.load(Ordering::Relaxed),
        inicio.elapsed().as_millis(),
        r.origem,
        r.custo,
        r.uso,
        r.motivo,
        r.texto.replace('\n', "\n    ")
    );
    Ok(r.texto)
}

async fn basico(motor: &Motor, gastos: &Consentimento) -> R<()> {
    for f in Funcao::TODAS {
        match motor.modelos_de(f).await {
            Ok(ms) => {
                let p = ms.iter().find(|m| m.padrao_em.contains(&f));
                println!(
                    "{f}: {} modelo(s), padrão {:?}",
                    ms.len(),
                    p.map(|m| (&m.id, m.online, m.situacao, m.contexto_max, m.capacidades))
                );
            }
            Err(e) => println!("{f}: {e}"),
        }
    }
    let mut s = motor.conversar(abertura("Responda em português, em uma frase.", 80));
    let ctx = Contexto::default();
    dizer(
        &mut s,
        Mensagem::usuario("Meu carro se chama Trovão. Que nome bom!"),
        &ctx,
    )
    .await?;
    let r = dizer(
        &mut s,
        Mensagem::usuario("Como se chama o meu carro?"),
        &ctx,
    )
    .await?;
    println!("lembrou: {}", r.contains("Trov"));
    println!("livro: {:?}", gastos.gasto()?);
    Ok(())
}

async fn imagem(motor: &Motor) -> R<()> {
    // Quadrado vermelho sobre fundo azul, sem depender de arquivo.
    let lado = 256_u32;
    let mut rgb = Vec::new();
    for y in 0..lado {
        for x in 0..lado {
            let dentro = (64..192).contains(&x) && (64..192).contains(&y);
            rgb.extend(if dentro { [220, 20, 20] } else { [20, 40, 200] });
        }
    }
    let mut png = Vec::new();
    {
        let mut e = png::Encoder::new(&mut png, lado, lado);
        e.set_color(png::ColorType::Rgb);
        e.write_header()?.write_image_data(&rgb)?;
    }
    let mut s = motor.conversar(abertura("Responda em português, curto.", 60));
    let m = Mensagem::usuario("Que forma e que cores aparecem nesta imagem?")
        .com_imagens([Imagem::nova(png)?]);
    dizer(&mut s, m, &Contexto::default()).await?;
    Ok(())
}

async fn cancelar(motor: &Motor) -> R<()> {
    // Um pedido por sessão: o primeiro carrega o modelo, para o cancelamento cair na geração.
    let mut s = motor.conversar(abertura("Escreva muito.", 2000));
    dizer(
        &mut s,
        Mensagem::usuario("Diga só: oi."),
        &Contexto::default(),
    )
    .await?;
    let ctx = Contexto::default();
    let c = ctx.cancelar.clone();
    let pedido = Mensagem::usuario("Conte uma história bem longa sobre um farol.");
    let quando: Arc<Mutex<Option<Instant>>> = Arc::default();
    let q2 = quando.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(2)).await;
        *q2.lock().unwrap() = Some(Instant::now());
        c.cancelar();
    });
    let r = dizer(&mut s, pedido, &ctx).await;
    let demora = quando.lock().unwrap().map(|t| t.elapsed().as_millis());
    println!("cancelada: {:?}; voltou {demora:?} ms depois", r.err());
    tokio::time::sleep(Duration::from_millis(300)).await;
    println!("na fila do motor: {}", motor.estado().await?.na_fila);
    let nova = Mensagem::usuario("Esqueça a história. Diga só: pronto.");
    dizer(&mut s, nova, &Contexto::default()).await?;
    Ok(())
}

async fn queda(motor: &Motor, processo: &Arc<Mutex<Processo>>) -> R<()> {
    let mut s = motor.conversar(abertura("Responda em português.", 400));
    s.tentativas = 8;
    s.espera = Duration::from_secs(1);
    let ctx = Contexto::default();
    dizer(
        &mut s,
        Mensagem::usuario("Guarde a senha: girassol. Diga ok."),
        &ctx,
    )
    .await?;
    let p = processo.clone();
    let derrubar = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(1500)).await;
        p.lock().unwrap().matar();
        println!("  (motor derrubado)");
        tokio::time::sleep(Duration::from_secs(2)).await;
        let r = p.lock().unwrap().reabrir().map_err(|e| e.to_string());
        println!("  (motor reaberto: {r:?})");
    });
    let m = Mensagem::usuario("Escreva um parágrafo longo sobre o mar e termine com a senha.");
    let r = dizer(&mut s, m, &ctx).await;
    derrubar.await?;
    let texto = r?.to_lowercase();
    println!("retomou com a memória: {}", texto.contains("girassol"));
    println!("mensagens no histórico: {}", s.historico().len());
    Ok(())
}

async fn reserva(motor: &Motor) -> R<()> {
    let antes = motor.estado().await?;
    for p in &antes.placas {
        println!("placa {}: {} MB livres", p.nome, p.vram_livre >> 20);
    }
    let mut r = motor
        .reservar_placa(PedidoReserva {
            cliente: "evengia-integracao".into(),
            bytes_vram: 4 << 30,
            ..Default::default()
        })
        .await?;
    for _ in 0..5 {
        match tokio::time::timeout(Duration::from_secs(3), r.mudou()).await {
            Ok(e) => println!("reserva: {e:?}"),
            Err(_) => break,
        }
        if r.estado().atendida {
            break;
        }
    }
    let atendida = r.estado().atendida;
    drop(r);
    println!("reserva atendida: {atendida}; solta ao fim");
    Ok(())
}

/// O que o motor oferece para baixar nas funções de geração.
async fn listar(motor: &Motor) -> R<()> {
    let b = motor.baixaveis(None).await?;
    println!("livre no disco: {} GB", b.disco_livre >> 30);
    for m in b.modelos.iter().filter(|m| m.funcao != Funcao::Conversa) {
        println!(
            "{} · {} · {:.1} GB · {:?} · {} · uso {:?} · pede aceite: {}",
            m.funcao,
            m.id,
            m.bytes as f64 / f64::from(1 << 30),
            m.estado,
            m.licenca.nome,
            m.uso_comercial,
            m.licenca.exige_aceite
        );
    }
    Ok(())
}

/// Baixa `ID` da função `FUNCAO`. Nunca modelo de texto, e nunca aceita licença: se o modelo pedir,
/// quem aceita é a pessoa, na tela.
async fn baixar(motor: &Motor) -> R<()> {
    let (id, funcao) = (std::env::var("ID")?, std::env::var("FUNCAO")?);
    let b = motor.baixaveis(None).await?;
    let m = b
        .modelos
        .iter()
        .find(|m| m.id == id && m.funcao.nome() == funcao && m.funcao != Funcao::Conversa)
        .ok_or("o motor não oferece esse modelo nessa função")?;
    if m.licenca.exige_aceite {
        return Err(format!("`{id}` pede aceite de licença: só uma pessoa aceita").into());
    }
    let ultimo = Mutex::new(Instant::now());
    let ctx = Contexto {
        progresso: Some(Arc::new(move |p| {
            let mut u = ultimo.lock().unwrap();
            if u.elapsed() > Duration::from_secs(20) {
                *u = Instant::now();
                println!("{} {:.0}%", p.etapa, 100.0 * p.fracao.unwrap_or(0.0));
            }
        })),
        ..Default::default()
    };
    let inicio = Instant::now();
    motor.baixar(m.funcao, &id, None, &ctx).await?;
    println!("{id}: pronto em {:.0} s", inicio.elapsed().as_secs_f64());
    Ok(())
}

/// Transcreve o WAV em `WAV` e compara com a frase em `FRASE` (a que `asset_voz` falou).
async fn transcrever(motor: &Motor) -> R<()> {
    // `WAVS`: arquivo com um caminho por linha; sai `caminho<tab>texto`.
    if let Ok(lista) = std::env::var("WAVS") {
        for caminho in std::fs::read_to_string(lista)?.lines() {
            let p = motor::PedidoTranscricao {
                wav: std::fs::read(caminho)?,
                idioma: Some("pt-BR".into()),
                vocabulario: None,
            };
            match motor.transcrever(p, &Contexto::default()).await {
                Ok(t) => println!("{caminho}\t{}", t.texto.trim()),
                Err(e) => println!("{caminho}\tERRO {e}"),
            }
        }
        return Ok(());
    }
    let wav = std::fs::read(std::env::var("WAV")?)?;
    let frase = std::env::var("FRASE")?;
    let inicio = Instant::now();
    let t = motor
        .transcrever(
            motor::PedidoTranscricao {
                wav,
                idioma: Some("pt-BR".into()),
                vocabulario: None,
            },
            &Contexto::default(),
        )
        .await?;
    let palavras = |t: &str| -> Vec<String> {
        t.to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|p| !p.is_empty())
            .map(str::to_string)
            .collect()
    };
    let (falada, ouvida) = (palavras(&frase), palavras(&t.texto));
    let certas = falada.iter().filter(|p| ouvida.contains(p)).count();
    println!(
        "falada:  {frase}\nouvida:  {}\npalavras certas: {certas} de {} · {} · {} · {:.1} s",
        t.texto,
        falada.len(),
        t.origem,
        t.custo,
        inicio.elapsed().as_secs_f64()
    );
    for x in &t.trechos {
        println!("  {:.1} a {:.1} s: {}", x.inicio_s, x.fim_s, x.texto);
    }
    Ok(())
}

/// Aprova o que pediria confirmação: quem roda este exemplo escolheu as chamadas. O teto continua
/// valendo, e o motor é só local.
struct Aprovar;

impl mcp::ConfirmHandler for Aprovar {
    fn confirmar(&self, _: mcp::ConfirmRequest) -> mcp::BoxFuture<'static, mcp::ConfirmDecision> {
        Box::pin(async { mcp::ConfirmDecision::Aprovar })
    }
}

fn abrir_projeto(projeto: &std::path::Path, motor: &Motor) -> R<(EngineHandle, McpServer)> {
    let mut cfg = EngineConfig::new(projeto, EngineMode::Headless);
    cfg.scripts = ScriptHostMode::Off;
    let engine = EngineHandle::open(cfg)?;
    let servidor = McpServer::new(McpConfig::new(projeto))?.with_confirm_handler(Arc::new(Aprovar));
    let provedor = EngineToolsProvider::new(engine.clone(), servidor.sandbox().clone())
        .com_motor(motor.clone());
    servidor.adicionar_provedor(Arc::new(provedor))?;
    for p in estudio::provedores() {
        servidor.adicionar_provedor(p)?;
    }
    Ok((engine, servidor))
}

/// Chama ferramentas do MCP em ordem no projeto `PROJETO` (criado se faltar). `CHAMADAS` é um arquivo
/// JSON: `[{"nome": "asset_imagem", "args": {...}, "cancelar_apos_s": 5}]`. Tarefas longas são
/// acompanhadas até o fim.
async fn chamadas(motor: &Motor, gastos: &Consentimento) -> R<()> {
    let projeto = PathBuf::from(std::env::var("PROJETO")?);
    if !projeto.join("projeto.evengia.ron").is_file() {
        world::Project::create(&projeto, "Amostras")?;
    }
    if let Ok(m) = std::env::var("MODELO_3D") {
        motor.escolher(Funcao::Modelo3d, motor::Escolha::Modelo(m));
    }
    let (engine, servidor) = abrir_projeto(&projeto, motor)?;
    let catalogo = Catalogo::novo(&servidor, "Integração");
    let lista: Vec<serde_json::Value> =
        serde_json::from_str(&std::fs::read_to_string(std::env::var("CHAMADAS")?)?)?;
    let mut falhas = 0;
    for c in &lista {
        let nome = c["nome"].as_str().unwrap_or_default();
        println!("## {nome} {}", c["args"]);
        let inicio = Instant::now();
        let r = catalogo.chamar(nome, c["args"].clone(), |_| {}).await;
        let o = match r {
            Ok(o) => o,
            Err(e) => {
                println!("ERRO: {}", e.mensagem);
                falhas += 1;
                continue;
            }
        };
        let id = o
            .estruturado
            .as_ref()
            .and_then(|v| v["tarefa"].as_str())
            .map(str::to_string);
        let Some(id) = id else {
            println!("{}", texto_de(&o));
            continue;
        };
        let mut ultima = String::new();
        let mut cancelada = false;
        loop {
            let Some(e) = servidor
                .tarefas()
                .esperar(&id, Duration::from_millis(500))
                .await
            else {
                break;
            };
            let agora = format!("{:?} {:.0}% {}", e.fase, 100.0 * e.progresso, e.mensagem);
            if agora != ultima {
                println!("  {:.1} s · {agora}", inicio.elapsed().as_secs_f64());
                ultima = agora;
            }
            if e.fase.terminou() {
                break;
            }
            let limite = c["cancelar_apos_s"].as_f64();
            if !cancelada && limite.is_some_and(|l| inicio.elapsed().as_secs_f64() > l) {
                println!("  (cancelando)");
                servidor.tarefas().cancelar(&id);
                cancelada = true;
            }
        }
        match servidor.tarefas().resultado(&id) {
            Some(o) => println!(
                "{}\n{}",
                texto_de(&o),
                serde_json::to_string(&o.estruturado)?
            ),
            None if cancelada => println!(
                "cancelada; fila do motor: {}",
                motor.estado().await?.na_fila
            ),
            None => falhas += 1,
        }
    }
    let p = projeto.join("assets").join("procedencia.ron");
    println!(
        "## procedência\n{}",
        std::fs::read_to_string(p).unwrap_or_default()
    );
    println!("livro: {:?}", gastos.gasto()?);
    engine.shutdown();
    if falhas > 0 {
        return Err(format!("{falhas} chamada(s) falharam").into());
    }
    Ok(())
}

/// Com `PRINTS`, grava ali as imagens dos resultados, numeradas.
fn guardar_print(base64: &str) {
    use base64::Engine as _;
    static N: AtomicU32 = AtomicU32::new(1);
    let Ok(pasta) = std::env::var("PRINTS") else {
        return;
    };
    let n = N.fetch_add(1, Ordering::Relaxed);
    let r = base64::engine::general_purpose::STANDARD
        .decode(base64)
        .map_err(|e| e.to_string())
        .and_then(|b| {
            std::fs::create_dir_all(&pasta)
                .and_then(|()| std::fs::write(format!("{pasta}/print_{n:02}.png"), b))
                .map_err(|e| e.to_string())
        });
    if let Err(e) = r {
        println!("print não gravado: {e}");
    }
}

fn texto_de(o: &mcp::ToolOutput) -> String {
    let partes: Vec<&str> = o
        .conteudo
        .iter()
        .map(|c| match c {
            mcp::Content::Text { text } => text.as_str(),
            mcp::Content::Image { data, .. } => {
                guardar_print(data);
                "(imagem)"
            }
        })
        .collect();
    partes.join("\n")
}

/// Agente sobre um projeto aberto, com o cancelamento automático depois de `segundos`.
fn agente_em(
    projeto: &std::path::Path,
    motor: &Motor,
    gastos: &Consentimento,
    engine: &EngineHandle,
    servidor: &McpServer,
    config: Config,
) -> R<(Agente, Tela, ControleTurno)> {
    let tela = Tela::nova(Arc::new(|| {}));
    let controle = ControleTurno::default();
    let agente = Agente::novo(Partes {
        projeto: projeto.into(),
        motor: motor.clone(),
        ferramentas: Arc::new(Catalogo::novo(servidor, "Integração")),
        desfazer: Arc::new(DesfazerEngine::novo(
            engine.clone(),
            servidor.desfazer().clone(),
            "Integração",
        )),
        gastos: gastos.clone(),
        tela: tela.clone(),
        controle: controle.clone(),
        config,
    })?;
    Ok((agente, tela, controle))
}

fn curto(t: &str, n: usize) -> String {
    t.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(n)
        .collect()
}

/// Chama uma ferramenta e, se ela virar tarefa, espera o fim. Devolve erro e texto.
async fn chamar(
    catalogo: &Catalogo,
    servidor: &McpServer,
    nome: &str,
    args: &Value,
) -> (bool, String) {
    let o = match catalogo.chamar(nome, args.clone(), |_| {}).await {
        Ok(o) => o,
        Err(e) => return (true, e.mensagem),
    };
    let id = o
        .estruturado
        .as_ref()
        .and_then(|v| v["tarefa"].as_str())
        .map(str::to_string);
    let Some(id) = id else {
        let dados = serde_json::to_string(&o.estruturado).unwrap_or_default();
        return (false, format!("{} {dados}", texto_de(&o)));
    };
    loop {
        match servidor
            .tarefas()
            .esperar(&id, Duration::from_millis(500))
            .await
        {
            Some(e) if !e.fase.terminou() => {}
            _ => break,
        }
    }
    match servidor.tarefas().resultado(&id) {
        Some(o) => (
            false,
            format!(
                "{} {}",
                texto_de(&o),
                serde_json::to_string(&o.estruturado).unwrap_or_default()
            ),
        ),
        None => (true, "a tarefa não terminou".into()),
    }
}

/// Casa de pedra e nuvem de chuva na cena inicial: vários pedidos da suíte falam delas.
fn por_casa_e_nuvem(projeto: &std::path::Path) -> R<()> {
    let arquivo = projeto.join("cenas/inicial.scene.ron");
    let mut cena: world::Scene = world::Scene::load(&arquivo)?;
    let params = [
        ("material".to_string(), world::Value::from("pedra")),
        ("com_chamine".to_string(), world::Value::Bool(true)),
    ];
    let mut casa = world::SceneEntity::new(
        "casa1",
        world::EntityKind::Prefab {
            caminho: "prefabs/casa.prefab.ron".into(),
            params: params.into(),
            overrides: Default::default(),
        },
    );
    casa.nome = "Casa de pedra".into();
    casa.transform.translation.x = -7.0;
    casa.transform.translation.z = -5.0;
    cena.entidades.push(casa);
    let mut nuvem = world::SceneEntity::new(
        "nuvem",
        world::EntityKind::Fonte(world::SourceDef::Nuvem {
            umidade: 0.8,
            altitude: 24.0,
            area: [6.0, 6.0].into(),
            taxa: 8.0,
            deriva: true,
        }),
    );
    nuvem.nome = "Nuvem de chuva".into();
    nuvem.transform.translation.x = 4.0;
    cena.entidades.push(nuvem);
    cena.save(&arquivo)?;
    Ok(())
}

/// A cena e os arquivos do projeto: o que um pedido pode mudar. Quem confere o efeito é `dados/juiz.py`.
fn retrato(engine: &EngineHandle, projeto: &std::path::Path) -> (Value, Vec<String>) {
    fn andar(raiz: &std::path::Path, pasta: &std::path::Path, v: &mut Vec<String>) {
        for e in std::fs::read_dir(pasta).into_iter().flatten().flatten() {
            let c = e.path();
            if e.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            if c.is_dir() {
                andar(raiz, &c, v);
            } else {
                let tamanho = e.metadata().map_or(0, |m| m.len());
                let rel = c.strip_prefix(raiz).unwrap_or(&c).display().to_string();
                v.push(format!("{} {tamanho}", rel.replace('\\', "/")));
            }
        }
    }
    let cena = engine.with(|e| serde_json::to_value(e.scene()));
    let mut arquivos = Vec::new();
    andar(projeto, projeto, &mut arquivos);
    arquivos.sort();
    (cena.unwrap_or(Value::Null), arquivos)
}

/// Um pedido em português por ferramenta (`SUITE`, JSON), com o efeito conferido no projeto.
///
/// Três resultados separados: escolheu a ferramenta, preencheu os parâmetros (a engine aceitou e os
/// nomes entre crases do pedido, ou os textos de `args`, estão lá) e o efeito está no projeto. Para
/// sozinha depois de dez falhas seguidas pela mesma causa.
///
/// Caso: `ferramenta` (ou `servem`, as que atendem um pedido em linguagem livre), `id`, `pedido`, `preparo` (chamadas antes), `depois` (chamadas que conferem, cada uma
/// com `contem` ou `nao_contem`). Cada resultado vai na hora para `SAIDA`; o que já está lá é pulado,
/// então dá para seguir em outra vez. Para depois de `LIMITE_S`; cada pedido tem `PEDIDO_S`.
///
/// `servem: ["*"]` é pedido de leigo, julgado depois pelo registro: aqui só memória, conexão ou tempo contam
/// como falha. `GUARDAR` é a pasta onde ficam os projetos, com a cena salva, para olhar e fotografar.
async fn suite(motor: &Motor, gastos: &Consentimento, base: &std::path::Path) -> R<()> {
    let casos: Vec<Value> =
        serde_json::from_str(&std::fs::read_to_string(std::env::var("SUITE")?)?)?;
    let saida = PathBuf::from(std::env::var("SAIDA")?);
    let modelo = std::env::var("MODELO").unwrap_or_else(|_| "padrão".into());
    let limite: u64 = std::env::var("LIMITE_S").map_or(Ok(1100), |v| v.parse())?;
    let por_pedido: u64 = std::env::var("PEDIDO_S").map_or(Ok(240), |v| v.parse())?;
    let guardar = std::env::var("GUARDAR").ok().map(PathBuf::from);
    let mut feitos: Vec<Value> = std::fs::read_to_string(&saida)
        .ok()
        .map_or(Ok(vec![]), |t| serde_json::from_str(&t))?;
    // A carga do modelo não conta no tempo do primeiro pedido.
    let oi = motor::PedidoPergunta {
        mensagens: vec![Mensagem::usuario("oi")],
        ..Default::default()
    };
    motor.perguntar(oi, &Contexto::default(), &|_| {}).await?;
    let inicio = Instant::now();
    let (mut seguidas, mut ultima) = (0_u32, "");
    for (i, caso) in casos.iter().enumerate() {
        let ferramenta = caso["id"]
            .as_str()
            .or(caso["ferramenta"].as_str())
            .unwrap_or_default();
        let textos = |v: &Value| -> Option<Vec<String>> {
            let v = v.as_array()?;
            Some(
                v.iter()
                    .filter_map(|x| x.as_str())
                    .map(str::to_string)
                    .collect(),
            )
        };
        let servem = textos(&caso["servem"]).unwrap_or_else(|| vec![ferramenta.into()]);
        let livre = servem.iter().any(|f| f == "*");
        let pedido = caso["pedido"].as_str().unwrap_or_default();
        let exigidos = textos(&caso["args"]).unwrap_or_else(|| {
            let v = pedido.split('`').skip(1).step_by(2);
            // O nome da própria ferramenta no pedido não é parâmetro.
            v.filter(|x| *x != ferramenta).map(str::to_string).collect()
        });
        if feitos
            .iter()
            .any(|f| f["ferramenta"] == ferramenta && f["modelo"] == modelo.as_str())
        {
            continue;
        }
        if inicio.elapsed().as_secs() > limite {
            println!("(limite de tempo; faltam {})", casos.len() - i);
            break;
        }
        // Projeto novo por caso: um não estraga o outro.
        let projeto = base.join(format!("caso{i}"));
        world::Project::create(&projeto, "Suíte")?;
        por_casa_e_nuvem(&projeto)?;
        let (engine, servidor) = abrir_projeto(&projeto, motor)?;
        let catalogo = Catalogo::novo(&servidor, "Integração");
        let vazio = vec![];
        let mut faltou = String::new();
        for p in caso["preparo"].as_array().unwrap_or(&vazio) {
            let (erro, t) = chamar(
                &catalogo,
                &servidor,
                p["nome"].as_str().unwrap_or_default(),
                &p["args"],
            )
            .await;
            if erro {
                faltou = format!("preparo {}: {}", p["nome"], curto(&t, 200));
            }
        }
        let config = Config {
            voltas_max: 8,
            // O mesmo caminho do usuário; `LIVRE` mede o modelo conduzindo sozinho.
            modo: if std::env::var("LIVRE").is_ok() {
                Modo::Livre
            } else {
                Modo::Automatico
            },
            ..Default::default()
        };
        let (mut agente, tela, controle) =
            agente_em(&projeto, motor, gastos, &engine, &servidor, config)?;
        let relogio = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(por_pedido)).await;
            controle.cancelar();
        });
        let antes = retrato(&engine, &projeto);
        let t0 = Instant::now();
        let fim = agente.turno(pedido, vec![], None).await;
        relogio.abort();
        let segundos = t0.elapsed().as_secs_f64();
        let depois = retrato(&engine, &projeto);
        let (mut chamou, mut certa, mut entrada, mut saiu, mut passos) =
            (false, false, 0, 0, vec![]);
        let mut recado = String::new();
        let mut avisos = vec![];
        for i in &tela.ver().itens {
            match &i.tipo {
                TipoItem::Ferramenta {
                    nome,
                    argumentos,
                    estado,
                    resultado,
                    ..
                } => {
                    // Pelo atalho, o nome vai nos argumentos.
                    let minha = servem.iter().any(|f| {
                        livre
                            || nome == f
                            || (nome == "ferramenta_usar"
                                && argumentos.contains(&format!("\"{f}\"")))
                    });
                    chamou |= minha;
                    certa |= minha
                        && *estado == EstadoItem::Ok
                        && exigidos.iter().all(|x| argumentos.contains(x.as_str()));
                    passos.push(format!(
                        "{nome} {estado:?} {} -> {}",
                        curto(argumentos, 2000),
                        curto(resultado, 1000)
                    ));
                }
                TipoItem::Assistente { texto, uso, .. } => {
                    entrada += uso.entrada;
                    saiu += uso.saida;
                    recado.clone_from(texto);
                }
                // Perguntas, recusas e avisos também são resposta para a pessoa.
                outro => avisos.push(curto(&format!("{outro:?}"), 600)),
            }
        }
        let mut efeito = true;
        for d in caso["depois"].as_array().unwrap_or(&vazio) {
            let nome = d["nome"].as_str().unwrap_or_default();
            let (erro, t) = chamar(&catalogo, &servidor, nome, &d["args"]).await;
            let tem = d["contem"].as_str().is_none_or(|c| t.contains(c));
            let sem = d["nao_contem"].as_str().is_none_or(|c| !t.contains(c));
            if erro || !tem || !sem {
                efeito = false;
                faltou = format!("{faltou} efeito: {nome} deu {}", curto(&t, 200));
            }
        }
        let conferiu = !caso["depois"].as_array().unwrap_or(&vazio).is_empty();
        let acertou = efeito && certa;
        let tudo = format!("{fim:?} {}", passos.join(" ")).to_lowercase();
        let causa = match (acertou, chamou, certa) {
            _ if livre && (tudo.contains("semmemoria") || tudo.contains("faltou memória")) => {
                "memória"
            }
            _ if livre && tudo.contains("motorindisponivel") => "conexão",
            _ if livre && !tudo.contains("cancelado") => "",
            (true, ..) => "",
            _ if format!("{fim:?}").contains("Cancelado") => "tempo",
            (_, false, _) => "não escolheu",
            (_, _, false) => "parâmetros",
            _ => "efeito",
        };
        if !chamou {
            faltou = format!("não chamou a ferramenta; {faltou}");
        } else if !certa {
            faltou = format!("chamou com erro; {faltou}");
        }
        println!(
            "{} {ferramenta} {segundos:.0} s {faltou}",
            if acertou { "ok   " } else { "FALTA" }
        );
        feitos.push(json!({
            "ferramenta": ferramenta, "modelo": modelo, "acertou": acertou, "pedido": pedido,
            "escolheu": chamou, "parametros": certa, "efeito": conferiu.then_some(efeito),
            "causa": causa, "faltou": faltou,
            "segundos": segundos, "entrada": entrada, "tokens_saida": saiu, "passos": passos,
            "cena_antes": antes.0, "cena_depois": depois.0,
            "arquivos": depois.1.iter().filter(|a| !antes.1.contains(a)).collect::<Vec<_>>(), "fim": format!("{fim:?}"), "recado": curto(&recado, 4000), "avisos": avisos,
        }));
        std::fs::write(&saida, serde_json::to_string_pretty(&feitos)?)?;
        if let Some(g) = &guardar {
            let (erro, t) = chamar(&catalogo, &servidor, "cena_salvar", &json!({})).await;
            if erro {
                println!(
                    "      não salvei a cena de {ferramenta}: {}",
                    curto(&t, 200)
                );
            }
            engine.shutdown();
            std::fs::create_dir_all(g)?;
            let fica = g.join(format!("{modelo}_{ferramenta}"));
            if let Err(e) = std::fs::rename(&projeto, &fica) {
                println!("      projeto de {ferramenta} não guardado: {e}");
            }
        } else {
            engine.shutdown();
        }
        let _ = std::fs::remove_dir_all(&projeto);
        seguidas = if causa.is_empty() || causa != ultima {
            u32::from(!causa.is_empty())
        } else {
            seguidas + 1
        };
        ultima = causa;
        if seguidas >= 10 {
            println!("(dez falhas seguidas por `{causa}`: parei)");
            break;
        }
    }
    let meus: Vec<&Value> = feitos
        .iter()
        .filter(|f| f["modelo"] == modelo.as_str())
        .collect();
    let conta = |c: &str| meus.iter().filter(|f| f[c] == true).count();
    println!(
        "{modelo}: {} pedidos; escolheu {}; parâmetros {}; efeito {} de {} conferidos; tudo certo {}",
        meus.len(),
        conta("escolheu"),
        conta("parametros"),
        conta("efeito"),
        meus.iter().filter(|f| f["efeito"].is_boolean()).count(),
        conta("acertou"),
    );
    Ok(())
}

/// Definições de todas as ferramentas, em JSON, na pasta de `SAIDA`.
fn catalogo(motor: &Motor, projeto: &std::path::Path) -> R<()> {
    let (engine, servidor) = abrir_projeto(projeto, motor)?;
    let v: Vec<Value> = Catalogo::novo(&servidor, "Integração")
        .ferramentas()
        .iter()
        .map(|d| json!({ "nome": d.nome, "descricao": d.descricao, "esquema": d.esquema }))
        .collect();
    std::fs::write(std::env::var("SAIDA")?, serde_json::to_string(&v)?)?;
    println!("{} ferramentas", v.len());
    engine.shutdown();
    Ok(())
}

/// Um jogo inteiro a partir de `PEDIDO`, na pasta `PROJETO`, como no chat.
async fn guiado(motor: &Motor, gastos: &Consentimento) -> R<()> {
    let projeto = PathBuf::from(std::env::var("PROJETO")?);
    world::Project::create(&projeto, "Guiado")?;
    let (engine, servidor) = abrir_projeto(&projeto, motor)?;
    let (mut agente, tela, _controle) = agente_em(
        &projeto,
        motor,
        gastos,
        &engine,
        &servidor,
        Config {
            // Só plano e regras validadas, sem abrir o jogo.
            so_regras: std::env::var("SO_REGRAS").is_ok(),
            ..Default::default()
        },
    )?;
    let inicio = Instant::now();
    let fim = agente
        .turno(&std::env::var("PEDIDO")?, vec![], Some(Missao::default()))
        .await;
    for i in &tela.ver().itens {
        match &i.tipo {
            TipoItem::Assistente { texto, .. } => println!("- {texto}"),
            TipoItem::Aviso { texto, .. } => println!("- aviso: {texto}"),
            TipoItem::Verificacao(r) => println!("- medição:\n{}", r.texto()),
            _ => {}
        }
    }
    println!("fim: {fim:?} em {:.0} s", inicio.elapsed().as_secs_f64());
    println!("livro: {:?}", gastos.gasto()?);
    engine.shutdown();
    Ok(())
}

/// Uma conversa com pedidos em sequência, separados por `||`. Cada um tem até `LIMITE_S` (padrão: 240).
async fn ferramentas(motor: Motor, gastos: Consentimento, projeto: PathBuf, pedido: &str) -> R<()> {
    let limite: u64 = std::env::var("LIMITE_S").map_or(Ok(240), |v| v.parse())?;
    let (engine, servidor) = abrir_projeto(&projeto, &motor)?;
    let antes = engine.with(|e| e.scene().entidades.len());
    let config = Config {
        voltas_max: 16,
        ..Default::default()
    };
    let (mut agente, tela, controle) =
        agente_em(&projeto, &motor, &gastos, &engine, &servidor, config)?;
    let mut vistos = 0;
    for pedido in pedido.split("||").map(str::trim) {
        println!("## {pedido}");
        let c = controle.clone();
        let relogio = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(limite)).await;
            c.cancelar();
        });
        let inicio = Instant::now();
        let fim = agente.turno(pedido, vec![], None).await;
        relogio.abort();
        println!("fim: {fim:?} em {:.1} s", inicio.elapsed().as_secs_f64());
        let itens = tela.ver().itens.clone();
        for i in &itens[vistos.min(itens.len())..] {
            match &i.tipo {
                TipoItem::Ferramenta {
                    nome,
                    argumentos,
                    estado,
                    resultado,
                    ..
                } => println!(
                    "- {nome} {estado:?}\n    args: {}\n    volta: {}",
                    curto(argumentos, 500),
                    curto(resultado, 400)
                ),
                TipoItem::Assistente { texto, uso, .. } if uso.saida > 0 => {
                    println!("- modelo ({uso:?}): {}", curto(texto, 500));
                }
                TipoItem::Aviso { texto, .. } => println!("- aviso: {texto}"),
                // Resposta montada pela engine, sem o modelo.
                TipoItem::Assistente { texto, .. } => println!("- resposta: {}", curto(texto, 900)),
                _ => {}
            }
        }
        vistos = itens.len();
    }
    let (depois, cena) = engine.with(|e| (e.scene().entidades.len(), e.scene_path().to_string()));
    println!("entidades: {antes} -> {depois}; cena {cena}");
    println!("livro: {:?}", gastos.gasto()?);
    engine.shutdown();
    Ok(())
}

#[tokio::main]
async fn main() -> R<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [bloco, exe, resto @ ..] = args.as_slice() else {
        return Err("uso: integracao_motor <bloco> <motor.exe> [argumentos do motor]".into());
    };
    let base = std::env::temp_dir().join(format!("evengia-integracao-{}", std::process::id()));
    let projeto = base.join("projeto");
    world::Project::create(&projeto, "Integração")?;
    let gastos = Consentimento::em(&base.join("usuario"), &projeto);

    let processo = Arc::new(Mutex::new(Processo::abrir(exe, resto)?));
    let _guarda = Guarda(processo.clone());
    let motor = Motor::novo();
    motor.definir_fiscal(Some(fiscal_do_projeto(gastos.clone())));
    esperar(&motor).await?;
    if motor.consentimento_online().await?.aceito {
        return Err("este motor aceita modelos online; a integração é só local".into());
    }
    if let Ok(m) = std::env::var("MODELO") {
        motor.escolher(Funcao::Conversa, motor::Escolha::Modelo(m));
    }
    let r = match bloco.as_str() {
        "basico" => basico(&motor, &gastos).await,
        "imagem" => imagem(&motor).await,
        "cancelar" => cancelar(&motor).await,
        "queda" => queda(&motor, &processo).await,
        "reserva" => reserva(&motor).await,
        "listar" => listar(&motor).await,
        "baixar" => baixar(&motor).await,
        "chamadas" => chamadas(&motor, &gastos).await,
        "transcrever" => transcrever(&motor).await,
        "catalogo" => catalogo(&motor, &projeto),
        "suite" => suite(&motor, &gastos, &base).await,
        "guiado" => guiado(&motor, &gastos).await,
        "ferramentas" => {
            let pedido = std::env::var("PEDIDO").unwrap_or_else(|_| {
                "Crie um material novo chamado `tijolo_azul`, coloque 3 caixas na cena, uma ao lado da outra, e salve a cena.".into()
            });
            // `PROJETO` guarda o resultado; sem ele, uma pasta temporária.
            let projeto = match std::env::var("PROJETO") {
                Ok(p) => {
                    world::Project::create(p.as_ref(), "Amostra")?;
                    PathBuf::from(p)
                }
                Err(_) => projeto,
            };
            ferramentas(motor.clone(), gastos, projeto, &pedido).await
        }
        b => Err(format!("bloco desconhecido: {b}").into()),
    };
    let _ = std::fs::remove_dir_all(&base);
    r
}
