//! Construção assistida pelo caminho da IA local, contra um motor-llm SIMULADO dentro deste
//! processo (servidor gRPC do mesmo contrato `motorllm.v1` num TCP local de porta livre),
//! para provar o caminho do LLM sem o motor de verdade:
//!
//! 1. o cliente manda o prompt com o catálogo de operações do compositor, os prefabs e
//!    materiais do projeto e o estado da cena, pedindo JSON com esquema (e sem ferramentas
//!    internas: nada sai da máquina);
//! 2. a primeira resposta do "cérebro" simulado é inválida (uma operação que o compositor não
//!    tem, uma operação de jogo malformada e nenhuma derrota): a validação recusa e o cliente
//!    pergunta de novo mostrando os erros (reparo);
//! 3. a segunda resposta é válida (o simulado responde com o plano que o planejador por regras
//!    faria para o mesmo pedido): vira o rascunho `motor-llm`, aplicado como um passo só de
//!    desfazer, desfeito, refeito, salvo e validado.
//!
//! Também confere que todos os exemplos do catálogo são operações válidas do compositor.
//!
//! `cargo run -p agents --release --features construcao --example builder_motor_simulado`

#[path = "playtest_comum/mod.rs"]
mod comum;

use agents::builder::{
    self, Agrupamento, Backend, ContextoProjeto, ItemResposta, OpcoesValidacao, RespostaConstrucao,
    Selecao, construir,
};
use agents::llm::proto::motor_server::{Motor, MotorServer};
use agents::llm::proto::{
    Capacidades, Delta, EstadoMotor, EventoGeracao, Fim, ListaModelos, Metricas, Modelo,
    PedidoGerar, Situacao, Vazio, evento_geracao, parte,
};
use agents::llm::{Endereco, MotorLlm, MotorLlmBloqueante};
use api::{EngineConfig, EngineHandle, EngineMode, ScriptHostMode};
use game::GameRules;
use sim_core::{Aabb, Dim, Vec3};
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};
use tonic::codegen::BoxStream;
use tonic::codegen::tokio_stream::wrappers::TcpListenerStream;
use tonic::{Request, Response, Status};
use world::Scene;

const PEDIDO: &str = "vila ribeirinha com ponte quebrada e uma missão de resgate";

#[derive(Default)]
struct Observado {
    pedidos: AtomicU32,
    com_ferramentas: AtomicU32,
    prompts: Mutex<Vec<String>>,
}

struct Simulado {
    obs: Arc<Observado>,
    valido: String,
}

fn modelo() -> Modelo {
    Modelo {
        nome: "cerebro-simulado".into(),
        repositorio: "evengia/simulado".into(),
        arquitetura: "simulado".into(),
        situacao: Situacao::NaVram as i32,
        dispositivo: "cpu".into(),
        capacidades: Some(Capacidades {
            texto: true,
            json: true,
            ..Default::default()
        }),
        padrao: true,
        contexto_max: 32768,
        ..Default::default()
    }
}

fn em_pedacos(texto: &str) -> BoxStream<EventoGeracao> {
    // Pedaços de até ~256 bytes, sem partir caracteres UTF-8.
    let mut pedacos: Vec<String> = Vec::new();
    let mut atual = String::new();
    for c in texto.chars() {
        atual.push(c);
        if atual.len() >= 256 {
            pedacos.push(std::mem::take(&mut atual));
        }
    }
    if !atual.is_empty() {
        pedacos.push(atual);
    }
    let mut eventos: Vec<Result<EventoGeracao, Status>> = pedacos
        .into_iter()
        .enumerate()
        .map(|(i, p)| {
            Ok(EventoGeracao {
                tipo: Some(evento_geracao::Tipo::Delta(Delta {
                    texto: p,
                    indice: i as u32,
                    ..Default::default()
                })),
            })
        })
        .collect();
    let n = eventos.len() as u32;
    eventos.push(Ok(EventoGeracao {
        tipo: Some(evento_geracao::Tipo::Fim(Fim {
            motivo: "fim".into(),
            metricas: Some(Metricas {
                tokens_gerados: n,
                dispositivo: "cpu".into(),
                total_ms: 1.0,
                ..Default::default()
            }),
            ..Default::default()
        })),
    }));
    Box::pin(tonic::codegen::tokio_stream::iter(eventos))
}

/// Primeira resposta: errada de propósito.
const INVALIDA: &str = r#"{"resumo": "vila com rio", "operacoes": [
  {"descricao": "Casa na vila", "categoria": "construção", "op": {"ColocarCasa": {"x": -10.0, "z": 3.0}}},
  {"descricao": "Objetivo de resgate", "categoria": "jogo", "op": {"Jogo": {"Adicionar": {"elemento": {"Objetivo": {"id": "resgatar", "titulo": "Resgate", "quando": "true"}}}}}},
  {"descricao": "Vitória", "categoria": "jogo", "op": {"Jogo": {"Adicionar": {"elemento": {"Vitoria": {"id": "fim", "condicoes": ["objectives_done()"]}}}}}}
]}"#;

#[tonic::async_trait]
impl Motor for Simulado {
    async fn saude(&self, _: Request<Vazio>) -> Result<Response<EstadoMotor>, Status> {
        Ok(Response::new(EstadoMotor {
            versao_motor: "simulado-1".into(),
            versao_protocolo: 2,
            modelos: vec![modelo()],
            clientes: 1,
            ..Default::default()
        }))
    }

    async fn modelos(&self, _: Request<Vazio>) -> Result<Response<ListaModelos>, Status> {
        Ok(Response::new(ListaModelos {
            modelos: vec![modelo()],
            padrao: "cerebro-simulado".into(),
        }))
    }

    async fn gerar(
        &self,
        request: Request<PedidoGerar>,
    ) -> Result<Response<BoxStream<EventoGeracao>>, Status> {
        let p = request.into_inner();
        self.obs.pedidos.fetch_add(1, Ordering::SeqCst);
        if !p
            .ferramentas_internas
            .as_ref()
            .is_some_and(|f| f.nomes.is_empty())
        {
            self.obs.com_ferramentas.fetch_add(1, Ordering::SeqCst);
        }
        let prompt: String = p
            .mensagens
            .last()
            .map(|m| {
                m.partes
                    .iter()
                    .filter_map(|x| match &x.tipo {
                        Some(parte::Tipo::Texto(t)) => Some(t.as_str()),
                        _ => None,
                    })
                    .collect()
            })
            .unwrap_or_default();
        let reparo = prompt.contains("foi recusada");
        self.obs
            .prompts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(prompt);
        let texto = if reparo {
            self.valido.as_str()
        } else {
            INVALIDA
        };
        Ok(Response::new(em_pedacos(texto)))
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Os exemplos do catálogo são operações válidas do compositor.
    let mut ok = 0;
    for o in builder::operacoes() {
        let v: serde_json::Value = serde_json::from_str(o.exemplo)?;
        match builder::ler_operacao(&v) {
            Ok(_) => ok += 1,
            Err(e) => println!("  exemplo do catálogo inválido ({}): {e}", o.nome),
        }
    }
    println!(
        "catálogo: {ok}/{} exemplos são operações válidas do compositor",
        builder::operacoes().len()
    );

    let dir = comum::pasta_saida()
        .join("builder_exemplos")
        .join("motor_simulado");
    comum::projeto_do_modelo(&dir, "vila simulada")?;
    let rel = "cenas/vila_simulada.scene.ron";
    let mut base: Scene<GameRules> = Scene::new("Nova fase", Dim::D3);
    base.sim.bounds = Some(Aabb::new(
        Vec3::new(-30.0, -6.0, -30.0),
        Vec3::new(30.0, 24.0, 30.0),
    ));
    base.save(&dir.join(rel))?;
    let mut ecfg = EngineConfig::new(&dir, EngineMode::Editor).with_scene(rel);
    ecfg.scripts = ScriptHostMode::Off;
    let handle = EngineHandle::open(ecfg)?;
    let ctx = ContextoProjeto::da_engine(&handle);

    // O "cérebro" simulado responde, no reparo, o plano que o planejador por regras faria.
    let plano = construir(PEDIDO, &ctx, &Backend::Regras)?;
    let valido = serde_json::to_string(&RespostaConstrucao {
        resumo: Some(format!("(cérebro simulado) {}", plano.resumo)),
        operacoes: plano
            .operacoes
            .iter()
            .map(|m| ItemResposta {
                descricao: m.descricao.clone(),
                categoria: Some(m.categoria.clone()),
                op: serde_json::to_value(&m.op).unwrap_or_default(),
            })
            .collect(),
    })?;

    let rt = tokio::runtime::Runtime::new()?;
    let obs = Arc::new(Observado::default());
    let (porta, parar, tarefa) = rt.block_on(async {
        let ouvinte = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let porta = ouvinte.local_addr()?.port();
        let (parar, sinal) = tokio::sync::oneshot::channel::<()>();
        let servico = MotorServer::new(Simulado {
            obs: obs.clone(),
            valido,
        })
        .max_decoding_message_size(64 << 20)
        .max_encoding_message_size(64 << 20);
        let tarefa = tokio::spawn(async move {
            let _ = tonic::transport::Server::builder()
                .add_service(servico)
                .serve_with_incoming_shutdown(TcpListenerStream::new(ouvinte), async {
                    let _ = sinal.await;
                })
                .await;
        });
        Ok::<_, std::io::Error>((porta, parar, tarefa))
    })?;
    println!("motor simulado em tcp://127.0.0.1:{porta}");

    let motor = MotorLlmBloqueante::com(MotorLlm::com_endereco(Endereco::Tcp {
        host: "127.0.0.1".into(),
        porta,
    }))?;
    println!("motor disponível: {}", motor.disponivel());
    let backend = Backend::Motor {
        motor: &motor,
        opcoes: builder::opcoes_padrao(),
        tentativas: 3,
    };
    let mut rascunho = construir(PEDIDO, &ctx, &backend)?;
    println!(
        "rascunho do backend '{}': {} operações\n  {}",
        rascunho.backend,
        rascunho.operacoes.len(),
        rascunho.resumo
    );
    for a in &rascunho.avisos {
        println!("  aviso: {a}");
    }
    {
        let prompts = obs.prompts.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(p0) = prompts.first() {
            println!(
                "prompt 1: {} caracteres; tem o catálogo (ColocarPrefab): {}; tem os prefabs do projeto (ponte.prefab.ron): {}",
                p0.len(),
                p0.contains("ColocarPrefab"),
                p0.contains("prefabs/ponte.prefab.ron")
            );
        }
        if let Some(p1) = prompts.get(1) {
            let erros: Vec<&str> = p1
                .lines()
                .filter(|l| l.starts_with("- operação") || l.starts_with("- a fase"))
                .collect();
            println!("prompt de reparo com {} erros apontados:", erros.len());
            for e in erros.iter().take(6) {
                println!("  {e}");
            }
        }
    }
    println!(
        "o motor viu {} pedidos (com ferramentas internas permitidas: {})",
        obs.pedidos.load(Ordering::SeqCst),
        obs.com_ferramentas.load(Ordering::SeqCst)
    );

    // Aplica tudo como UM passo de desfazer; desfaz (cena vazia de novo) e refaz.
    let r = builder::aplicar(
        &handle,
        &mut rascunho,
        &Selecao::Todas,
        Agrupamento::PassoUnico,
    )?;
    let n_cena = handle.with(|e| e.scene().entidades.len());
    handle.with_mut(|e| e.undo())?;
    let vazia = handle.with(|e| e.scene().entidades.is_empty());
    handle.with_mut(|e| e.redo())?;
    println!(
        "aplicadas {} operações em {} passo(s) de desfazer ({n_cena} entidades); desfazer deixa a cena vazia: {vazia}; refeito: {} entidades",
        r.aplicadas.len(),
        r.passos_desfazer,
        handle.with(|e| e.scene().entidades.len())
    );
    let salvo = handle.with_mut(|e| e.save_scene(""))?;
    println!("cena salva em {salvo}");
    let v = builder::validar(
        &handle,
        &OpcoesValidacao {
            partidas: 0,
            ..OpcoesValidacao::default()
        },
    )?;
    println!("validação estática (regras + navegação):\n{}", v.texto());
    handle.shutdown();
    // Solta o cliente antes de desligar o servidor (o desligamento espera as conexões).
    drop(motor);
    let _ = parar.send(());
    rt.block_on(async {
        let _ = tarefa.await;
    });
    let reparou = obs.pedidos.load(Ordering::SeqCst) >= 2 && rascunho.backend == "motor-llm";
    if !reparou || !v.ok || ok != builder::operacoes().len() {
        return Err("o caminho do LLM não fechou".into());
    }
    Ok(())
}
