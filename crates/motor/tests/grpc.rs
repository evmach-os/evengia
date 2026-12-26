//! A tradução gRPC contra um servidor do mesmo contrato, em TCP local.

use motor::proto::do_cliente::Conteudo as Pedido;
use motor::proto::do_motor::Conteudo as Resposta;
use motor::proto::motor_server::{Motor as Servico, MotorServer};
use motor::proto::{self, DoCliente, DoMotor};
use motor::*;
use serde_json::json;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;
use tokio_stream::wrappers::{ReceiverStream, TcpListenerStream};
use tonic::codegen::BoxStream;
use tonic::{Request, Status, Streaming};

/// Responde a cada `Gerar`: "ferramenta" chama duas; "cair" fecha o canal na primeira vez.
#[derive(Clone, Default)]
struct Falso {
    /// Protocolo anunciado (0 = 2).
    versao: u32,
    cancelados: Arc<Mutex<Vec<String>>>,
    aceites: Arc<Mutex<Vec<String>>>,
    vistos: Arc<Mutex<Vec<Pedido>>>,
    caiu: Arc<Mutex<bool>>,
}

fn dizer(c: Resposta) -> Result<DoMotor, Status> {
    Ok(DoMotor { conteudo: Some(c) })
}

#[tonic::async_trait]
impl Servico for Falso {
    async fn canal(
        &self,
        req: Request<Streaming<DoCliente>>,
    ) -> Result<tonic::Response<BoxStream<DoMotor>>, Status> {
        let mut entrada = req.into_inner();
        let (tx, rx) = mpsc::channel(32);
        let eu = self.clone();
        tokio::spawn(async move {
            while let Ok(Some(m)) = entrada.message().await {
                let Some(c) = m.conteudo else { continue };
                eu.vistos.lock().unwrap().push(c.clone());
                match c {
                    Pedido::AbrirSessao(a) => {
                        let r = proto::SessaoAberta {
                            pedido_id: a.pedido_id,
                            sessao_id: a.sessao_id,
                            modelo: "modelo-do-motor".into(),
                            ..Default::default()
                        };
                        let _ = tx.send(dizer(Resposta::SessaoAberta(r))).await;
                    }
                    Pedido::Adicionar(a) => {
                        let r = proto::Adicionado {
                            pedido_id: a.pedido_id,
                            sessao_id: a.sessao_id,
                            ..Default::default()
                        };
                        let _ = tx.send(dizer(Resposta::Adicionado(r))).await;
                    }
                    Pedido::Gerar(g) => {
                        let texto = match g.partes.first().and_then(|p| p.tipo.clone()) {
                            Some(proto::parte::Tipo::Texto(t)) => t,
                            _ => String::new(),
                        };
                        if texto == "cair"
                            && !std::mem::replace(&mut *eu.caiu.lock().unwrap(), true)
                        {
                            return;
                        }
                        let mut fim = proto::Fim {
                            pedido_id: g.pedido_id.clone(),
                            motivo: "fim".into(),
                            texto: "ok".into(),
                            ..Default::default()
                        };
                        if texto == "ferramenta" {
                            fim.motivo = "ferramenta".into();
                            fim.chamadas = ["a", "b"]
                                .iter()
                                .map(|id| proto::ChamadaFerramenta {
                                    pedido_id: g.pedido_id.clone(),
                                    chamada_id: (*id).into(),
                                    nome: "arquivo_ler".into(),
                                    argumentos_json: "{\"caminho\":\"x\"}".into(),
                                    ..Default::default()
                                })
                                .collect();
                            // Como o motor: cada chamada vem no fluxo e de novo no fim.
                            for c in fim.chamadas.clone() {
                                let _ = tx.send(dizer(Resposta::ChamadaFerramenta(c))).await;
                            }
                        }
                        let _ = tx.send(dizer(Resposta::Fim(fim))).await;
                    }
                    _ => {}
                }
            }
        });
        Ok(tonic::Response::new(Box::pin(ReceiverStream::new(rx))))
    }

    async fn saude(
        &self,
        _: Request<proto::Vazio>,
    ) -> Result<tonic::Response<proto::EstadoMotor>, Status> {
        Ok(tonic::Response::new(proto::EstadoMotor {
            versao_motor: "teste".into(),
            versao_protocolo: self.versao.max(2),
            ..Default::default()
        }))
    }

    async fn modelos_imagem(
        &self,
        _: Request<proto::Vazio>,
    ) -> Result<tonic::Response<proto::ListaModelosImagem>, Status> {
        Ok(tonic::Response::new(proto::ListaModelosImagem {
            modelos: vec![proto::ModeloImagem {
                id: "pintor".into(),
                nome: "Pintor".into(),
                pronto: true,
                ..Default::default()
            }],
        }))
    }

    async fn padroes(
        &self,
        _: Request<proto::Vazio>,
    ) -> Result<tonic::Response<proto::ListaPadroes>, Status> {
        Ok(tonic::Response::new(proto::ListaPadroes {
            padroes: vec![proto::PadraoFuncao {
                funcao: "imagem".into(),
                em_uso: "pintor".into(),
                ..Default::default()
            }],
        }))
    }

    async fn baixaveis(
        &self,
        _: Request<proto::PedidoBaixaveis>,
    ) -> Result<tonic::Response<proto::ListaBaixaveis>, Status> {
        Ok(tonic::Response::new(proto::ListaBaixaveis {
            modelos: vec![proto::Baixavel {
                funcao: "imagem".into(),
                id: "pintor".into(),
                licenca: "Pesquisa".into(),
                versao_licenca: "3".into(),
                uso_comercial: "proibido".into(),
                ..Default::default()
            }],
            disco_livre: 10,
        }))
    }

    async fn baixar(
        &self,
        r: Request<proto::PedidoBaixar>,
    ) -> Result<tonic::Response<BoxStream<proto::Baixavel>>, Status> {
        let r = r.into_inner();
        self.aceites.lock().unwrap().push(r.licenca_aceita.clone());
        if r.licenca_aceita != "3" {
            let mut s = Status::failed_precondition("aceite a licença");
            s.metadata_mut()
                .insert("motivo", "licenca_nao_aceita".parse().unwrap());
            return Err(s);
        }
        let b = proto::Baixavel {
            estado: "pronto".into(),
            ..Default::default()
        };
        Ok(tonic::Response::new(Box::pin(tokio_stream::iter([Ok(b)]))))
    }

    /// "devagar" fica gerando até ser cancelada; o resto termina na hora.
    async fn gerar_imagem(
        &self,
        r: Request<proto::PedidoImagem>,
    ) -> Result<tonic::Response<BoxStream<proto::TarefaImagem>>, Status> {
        let devagar = r.into_inner().positivo == "devagar";
        let (tx, rx) = mpsc::channel(4);
        let cancelados = self.cancelados.clone();
        tokio::spawn(async move {
            let t = |estado: &str| proto::TarefaImagem {
                id: "i1".into(),
                modelo: "pintor".into(),
                estado: estado.into(),
                imagens: vec!["imagem-1.png".into()],
                ..Default::default()
            };
            let _ = tx.send(Ok(t("gerando"))).await;
            while devagar && cancelados.lock().unwrap().is_empty() {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
            let fim = if devagar { "cancelada" } else { "pronta" };
            let _ = tx.send(Ok(t(fim))).await;
        });
        Ok(tonic::Response::new(Box::pin(ReceiverStream::new(rx))))
    }

    async fn tarefas_imagem(
        &self,
        r: Request<proto::PedidoTarefasImagem>,
    ) -> Result<tonic::Response<proto::ListaTarefasImagem>, Status> {
        Ok(tonic::Response::new(proto::ListaTarefasImagem {
            tarefas: vec![proto::TarefaImagem {
                id: r.into_inner().id,
                estado: "cancelada".into(),
                ..Default::default()
            }],
        }))
    }

    async fn cancelar_imagem(
        &self,
        r: Request<proto::PedidoTarefasImagem>,
    ) -> Result<tonic::Response<proto::Vazio>, Status> {
        self.cancelados.lock().unwrap().push(r.into_inner().id);
        Ok(tonic::Response::new(proto::Vazio {}))
    }

    async fn arquivo_imagem(
        &self,
        _: Request<proto::PedidoArquivoImagem>,
    ) -> Result<tonic::Response<BoxStream<proto::PedacoArquivo>>, Status> {
        let p = |d: &[u8]| {
            Ok(proto::PedacoArquivo {
                dados: d.to_vec(),
                total: 5,
            })
        };
        Ok(tonic::Response::new(Box::pin(tokio_stream::iter([
            p(b"abc"),
            p(b"de"),
        ]))))
    }

    async fn modelos(
        &self,
        _: Request<proto::Vazio>,
    ) -> Result<tonic::Response<proto::ListaModelos>, Status> {
        Ok(tonic::Response::new(proto::ListaModelos {
            modelos: vec![proto::Modelo {
                nome: "modelo-do-motor".into(),
                padrao: true,
                ..Default::default()
            }],
            ..Default::default()
        }))
    }
}

async fn servir() -> (Falso, Motor) {
    servir_versao(2).await
}

async fn servir_versao(versao: u32) -> (Falso, Motor) {
    let falso = Falso {
        versao,
        ..Default::default()
    };
    let ouvinte = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let porta = ouvinte.local_addr().unwrap().port();
    let servico = MotorServer::new(falso.clone());
    tokio::spawn(async move {
        tonic::transport::Server::builder()
            .add_service(servico)
            .serve_with_incoming(TcpListenerStream::new(ouvinte))
            .await
            .unwrap();
    });
    let motor = Motor::com_endereco(Endereco::Tcp {
        host: "127.0.0.1".into(),
        porta,
    });
    (falso, motor)
}

fn abertura() -> Abertura {
    Abertura {
        nome: "t".into(),
        ferramentas: vec![Ferramenta {
            nome: "arquivo_ler".into(),
            descricao: String::new(),
            esquema: json!({"type": "object"}),
        }],
        ..Default::default()
    }
}

#[tokio::test]
async fn chamadas_nao_se_repetem_e_a_origem_vem_na_resposta() {
    let (falso, motor) = servir().await;
    let mut s = motor.conversar(abertura());
    let ctx = Contexto::default();
    let r = s
        .enviar(vec![Mensagem::usuario("ferramenta")], &ctx, &|_| {})
        .await
        .unwrap();
    assert_eq!(r.motivo, Motivo::Ferramenta);
    assert_eq!(r.chamadas.len(), 2);
    assert_eq!(r.origem.modelo, "modelo-do-motor");
    assert_eq!(
        r.origem.online,
        Some(false),
        "a versão 2 não tinha modelos online"
    );
    assert_eq!(r.custo, Custo::Dolares(0.0));

    let resultado = Mensagem::resultados(vec![ResultadoFerramenta {
        chamada_id: "a".into(),
        nome: "arquivo_ler".into(),
        conteudo: "x".into(),
        recuperada: false,
    }]);
    s.enviar(vec![resultado], &ctx, &|_| {}).await.unwrap();
    let vistos = falso.vistos.lock().unwrap();
    let abrir = vistos
        .iter()
        .find_map(|p| match p {
            Pedido::AbrirSessao(a) => Some(a),
            _ => None,
        })
        .unwrap();
    assert!(abrir.modelo.is_empty(), "Padrao não envia modelo");
    assert!(abrir.parametros.as_ref().unwrap().max_tokens.unwrap() > 256);
    assert_eq!(
        abrir.ferramentas_internas.as_ref().unwrap().nomes.len(),
        0,
        "sem busca na web por conta própria"
    );
    assert!(
        vistos
            .iter()
            .any(|p| matches!(p, Pedido::Adicionar(a) if a.papel == "tool"))
    );
}

#[tokio::test]
async fn canal_que_fecha_no_meio_reabre() {
    let (falso, motor) = servir().await;
    let mut s = motor.conversar(abertura());
    s.espera = std::time::Duration::from_millis(1);
    let r = s
        .enviar(
            vec![Mensagem::usuario("cair")],
            &Contexto::default(),
            &|_| {},
        )
        .await
        .unwrap();
    assert_eq!(r.texto, "ok");
    let aberturas = falso
        .vistos
        .lock()
        .unwrap()
        .iter()
        .filter(|p| matches!(p, Pedido::AbrirSessao(_)))
        .count();
    assert_eq!(aberturas, 2);
}

#[tokio::test]
async fn recurso_que_o_protocolo_nao_tem() {
    let (_, motor) = servir().await;
    let e = motor
        .musica(
            PedidoMusica {
                descricao: "calma".into(),
                duracao_s: 10.0,
                ..Default::default()
            },
            &Contexto::default(),
        )
        .await
        .unwrap_err();
    assert_eq!(
        e,
        ErroMotor::RecursoAusente {
            recurso: Recurso::Musica,
            protocolo: 2
        }
    );
}

fn imagem(descricao: &str) -> PedidoImagem {
    PedidoImagem {
        descricao: descricao.into(),
        tamanho: [512, 512],
        ..Default::default()
    }
}

#[tokio::test]
async fn imagem_vem_inteira_com_origem_e_restricao() {
    let (_, motor) = servir_versao(8).await;
    let e = motor
        .estimar(&PedidoAsset::Imagem(imagem("casa")))
        .await
        .unwrap();
    assert_eq!(e.origem.modelo, "pintor");
    assert_eq!(e.custo, Custo::Dolares(0.0));
    assert!(e.licenca.unwrap().restricao.unwrap().contains("proibido"));
    let r = motor
        .gerar_imagem(imagem("casa"), &Contexto::default())
        .await
        .unwrap();
    assert_eq!(r.dados, b"abcde");
    assert_eq!(r.origem.online, Some(false));
}

#[tokio::test]
async fn cancelar_e_abandonar_cancelam_no_motor() {
    let (falso, motor) = servir_versao(8).await;
    let ctx = Contexto::default();
    let sinal = ctx.cancelar.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        sinal.cancelar();
    });
    let vista: Arc<Mutex<Option<String>>> = Arc::default();
    let v2 = vista.clone();
    let ctx = Contexto {
        progresso: Some(Arc::new(move |p| *v2.lock().unwrap() = p.tarefa)),
        ..ctx
    };
    let r = motor.gerar_imagem(imagem("devagar"), &ctx).await;
    assert_eq!(vista.lock().unwrap().as_deref(), Some("imagem:i1"));
    let custo = motor.custo_da_tarefa("imagem:i1").await.unwrap();
    assert_eq!(custo, Some(Custo::Dolares(0.0)));
    assert!(motor.custo_da_tarefa("x:1").await.is_err());
    assert_eq!(r.unwrap_err(), ErroMotor::Cancelado);
    assert_eq!(*falso.cancelados.lock().unwrap(), ["i1"]);

    let (falso, motor) = servir_versao(8).await;
    let ctx = Contexto::default();
    let abandonada = tokio::time::timeout(
        std::time::Duration::from_millis(300),
        motor.gerar_imagem(imagem("devagar"), &ctx),
    );
    assert!(abandonada.await.is_err());
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert_eq!(*falso.cancelados.lock().unwrap(), ["i1"]);
}

#[tokio::test]
async fn baixar_so_com_o_aceite_da_versao_mostrada() {
    let (falso, motor) = servir_versao(8).await;
    let ctx = Contexto::default();
    let b = motor.baixaveis(None).await.unwrap().modelos.remove(0);
    assert!(b.licenca.exige_aceite);
    let e = motor.baixar(b.funcao, &b.id, None, &ctx).await.unwrap_err();
    assert!(matches!(
        e,
        ErroMotor::Motor {
            codigo: CodigoMotor::LicencaNaoAceita,
            ..
        }
    ));
    let aceite = AceitePessoa::registrar(b.versao_licenca);
    motor
        .baixar(b.funcao, &b.id, Some(aceite), &ctx)
        .await
        .unwrap();
    assert_eq!(*falso.aceites.lock().unwrap(), ["", "3"]);
}

#[tokio::test]
async fn motor_antigo_diz_a_versao_necessaria() {
    let (_, motor) = servir_versao(7).await;
    let e = motor
        .reservar_placa(PedidoReserva::default())
        .await
        .unwrap_err();
    assert!(e.to_string().contains("precisa do 8"), "{e}");
}

#[tokio::test]
async fn historico_leva_a_chamada_so_na_versao_8() {
    for (versao, nativa) in [(7, false), (8, true)] {
        let (falso, motor) = servir_versao(versao).await;
        let historico = vec![
            Mensagem::usuario("leia"),
            Mensagem {
                papel: Papel::Assistente,
                partes: vec![Parte::Chamada(ChamadaFerramenta {
                    id: "a".into(),
                    nome: "arquivo_ler".into(),
                    argumentos: json!({"caminho": "x"}),
                    ..Default::default()
                })],
            },
        ];
        motor
            .retomar(abertura(), historico)
            .enviar(
                vec![Mensagem::usuario("siga")],
                &Contexto::default(),
                &|_| {},
            )
            .await
            .unwrap();
        let achou = falso.vistos.lock().unwrap().iter().any(|p| {
            matches!(p, Pedido::Adicionar(a) if a.partes.iter().any(|p| matches!(
                p.tipo,
                Some(proto::parte::Tipo::ChamadaFerramenta(_))
            )))
        });
        assert_eq!(achou, nativa, "protocolo {versao}");
    }
}
