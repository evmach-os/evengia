//! A API gRPC recusa quem não tem a chave da execução.

use api::proto::{self, engine_client::EngineClient};
use api::{
    Acesso, ChaveApi, EngineConfig, EngineHandle, EngineMode, GrpcServer, ScriptHostMode,
    ServerConfig,
};
use tonic::Code;
use tonic::transport::Channel;

#[test]
fn toda_chamada_precisa_da_chave() {
    let pasta = std::env::temp_dir().join(format!("evengia-api-chave-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&pasta);
    let projeto = world::Project::create(&pasta, "chave").expect("projeto");
    let mut cfg = EngineConfig::new(&projeto.raiz, EngineMode::Headless);
    cfg.scripts = ScriptHostMode::Off;
    let engine = EngineHandle::open(cfg).expect("engine");
    let mut sc = ServerConfig::with_port(0);
    sc.publicar = false;
    let fechado = GrpcServer::start(engine.clone(), sc).expect("servidor");
    assert!(
        Acesso::do_projeto(&projeto.raiz).is_none(),
        "sem publicar, a chave não vai para o disco"
    );
    drop(fechado);

    let servidor = GrpcServer::start(engine, ServerConfig::with_port(0)).expect("servidor");
    let acesso = Acesso::do_projeto(&projeto.raiz).expect("acesso publicado");
    assert_eq!(acesso.endereco, servidor.uri());
    let rt = tokio::runtime::Runtime::new().expect("tokio");
    rt.block_on(async {
        let canal = Channel::from_shared(servidor.http_uri())
            .expect("endereço")
            .connect()
            .await
            .expect("conexão");
        let sem = EngineClient::new(canal.clone())
            .get_info(proto::Empty {})
            .await;
        assert_eq!(sem.unwrap_err().code(), Code::Unauthenticated);
        let errada = ChaveApi::sortear().expect("chave");
        let r = EngineClient::with_interceptor(canal.clone(), errada)
            .get_info(proto::Empty {})
            .await;
        assert_eq!(r.unwrap_err().code(), Code::Unauthenticated);
        let r = EngineClient::with_interceptor(canal, acesso.chave)
            .get_info(proto::Empty {})
            .await;
        assert!(r.is_ok());
    });
}
