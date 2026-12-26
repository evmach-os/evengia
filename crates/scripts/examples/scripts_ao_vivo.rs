//! Scripts C# ao vivo: sobe a engine (modo Runtime, tocando) com a API gRPC e o host de scripts
//! de verdade (`evengia-scripthost`) sobre `<projeto>/scripts`, e então:
//!
//! 1. espera o script de exemplo carregar e conferir as operações de cena que ele faz no formato
//!    real de `world::edit::SceneOp` (mover, gatilho, variável inicial; autor `script` no
//!    histórico), a fala (`dialog.line`) e a ação `animar`;
//! 2. altera o `.cs` várias vezes com o jogo rodando e mede o tempo até o efeito aparecer numa
//!    variável de jogo (meta: menos de 1 s);
//! 3. injeta um erro de compilação e lê o diagnóstico com arquivo e linha por `Scripts.GetStatus`
//!    (gRPC); corrige e confere a volta ao normal;
//! 4. desliga tudo (o host é encerrado junto).
//!
//! ```text
//! dotnet build scripting/Evengia.Scripting.sln      # uma vez, para existir o evengia-scripthost
//! cargo run -p scripts --example scripts_ao_vivo
//! ```
//!
//! O executável do host vem de `EVENGIA_SCRIPTHOST`, de ao lado do exemplo ou de
//! `scripting/src/Evengia.ScriptHost/bin/*/net10.0/`.

#[path = "../../api/examples/comum/mod.rs"]
mod comum;

use api::proto::{self, scripts_client::ScriptsClient};
use api::{EngineConfig, EngineHandle, EngineMode, GrpcServer, ServerConfig, SubscribeOptions};
use std::error::Error;
use std::path::Path;
use std::time::{Duration, Instant};
use world::{Author, Value};

type R<T> = Result<T, Box<dyn Error>>;

/// Linha (1-based) com o erro injetado na versão quebrada do script.
const LINHA_DO_ERRO: u32 = 14;

fn script(versao: i64) -> String {
    format!(
        r#"// Script de medição do exemplo scripts_ao_vivo (versão {versao}).
using Evengia.Sdk;

namespace AoVivo;

[Script("medidor")]
public sealed class Medidor : GameScript
{{
    private static readonly int Versao = {versao};

    public override void OnStart(ScriptContext ctx)
    {{
        ctx.Vars.Set("versao_script", Versao);
        ctx.Log.Info($"medidor v{{Versao}} começou");
        if (Versao == 1)
        {{
            // Operações de cena no formato real (world::edit::SceneOp), autor "script".
            ctx.Scene.Apply(
                SceneOp.SetTransform("monte", Transform.At(6f, 0.5f, -3f)),
                SceneOp.AddTrigger("zona_medidor", new Vec3(0f, 1f, 8f), new Vec3(2f, 1f, 2f), "jogador"),
                SceneOp.SetVar("inicial_do_medidor", 42));
            ctx.Scene.AddTag("monte", "medido");
            ctx.Game.Say("monte", "Olá do script!", listener: "jogador");
            ctx.Entities.Animate("monte", "acenar");

            // Leitura em massa pela memória compartilhada (layout real do núcleo).
            var shm = ctx.Sim.ReadSharedParticles();
            var vivas = 0;
            for (var i = 0; i < shm.Count; i++)
            {{
                if (shm.IsAlive(i))
                {{
                    vivas++;
                }}
            }}

            ctx.Vars.Set("shm_vivas", vivas);
            ctx.Vars.Set("shm_consistente", shm.Consistent);
        }}
    }}

    public override void OnTick(ScriptContext ctx, float dt)
    {{
        if (ctx.Ticks % 10 == 0)
        {{
            ctx.Vars.Set("ticks_medidor", ctx.Ticks);
        }}
    }}
}}
"#
    )
}

/// Versão com erro de sintaxe na linha [`LINHA_DO_ERRO`].
fn script_quebrado() -> String {
    let mut linhas: Vec<String> = script(99).lines().map(str::to_string).collect();
    linhas[LINHA_DO_ERRO as usize - 1] = "        int quebrado = ;".into();
    linhas.join("\n")
}

fn escreve(arquivo: &Path, texto: &str) -> R<()> {
    std::fs::write(arquivo, texto)?;
    Ok(())
}

/// Espera a condição (consulta a cada 2 ms) e devolve o tempo gasto.
fn espera(prazo: Duration, mut f: impl FnMut() -> bool) -> Option<Duration> {
    let t0 = Instant::now();
    while t0.elapsed() < prazo {
        if f() {
            return Some(t0.elapsed());
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    None
}

fn versao(h: &EngineHandle) -> Option<i64> {
    h.with(|e| e.var("versao_script")).and_then(|v| v.as_i64())
}

fn main() -> R<()> {
    api::init_tracing();
    scripts::registrar();
    if api::scripts::find_script_host().is_none() {
        return Err("evengia-scripthost não encontrado: rode `dotnet build scripting/Evengia.Scripting.sln` ou defina EVENGIA_SCRIPTHOST".into());
    }
    let projeto = comum::ProjetoTemporario::novo("scripts")?;
    let arquivo = projeto.raiz().join("scripts").join("Medidor.cs");
    escreve(&arquivo, &script(1))?;

    let cfg = EngineConfig::new(projeto.raiz(), EngineMode::Runtime)
        .with_scene("cenas/inicial.scene.ron");
    let handle = EngineHandle::open(cfg)?;
    let mut falas = handle.subscribe(SubscribeOptions {
        prefixos: vec!["dialog.".into()],
        tick_a_cada: 0,
        cliente: "exemplo".into(),
    });
    let mut servidor = GrpcServer::start(handle.clone(), ServerConfig::with_port(0))?;
    println!(
        "API em {}; host de scripts pid {:?}",
        servidor.uri(),
        handle.with(|e| e.script_host_pid())
    );

    // 1. Carga inicial (compilação fria do Roslyn).
    let t = espera(Duration::from_secs(90), || versao(&handle) == Some(1))
        .ok_or("o script não carregou em 90 s")?;
    println!(
        "\n[1] script v1 carregado e rodando {:.2} s depois de abrir a porta",
        t.as_secs_f64()
    );
    espera(Duration::from_secs(5), || {
        handle.with(|e| {
            e.world().game.gatilho("zona_medidor").is_some()
                && e.scene()
                    .entity("monte")
                    .is_some_and(|m| m.tags.iter().any(|t| t == "medido"))
                && e.world()
                    .acoes
                    .get("monte")
                    .is_some_and(|a| a.contains_key("animar"))
        })
    })
    .ok_or("as operações do script (gatilho, etiqueta, animação) não apareceram em 5 s")?;
    let (hist, monte_x, inicial, tags, acao) = handle.with(|e| {
        (
            e.history().entradas.clone(),
            e.scene().entity("monte").map(|m| m.transform.translation.x),
            e.scene().game.variaveis.get("inicial_do_medidor").cloned(),
            e.scene().entity("monte").map(|m| m.tags.clone()),
            e.world()
                .acoes
                .get("monte")
                .and_then(|a| a.get("animar"))
                .map(|a| a.params.clone()),
        )
    });
    for h in &hist {
        println!("  histórico #{} [{}] {}", h.indice, h.autor, h.descricao);
    }
    let autor_ok = !hist.is_empty() && hist.iter().all(|h| h.autor == Author::Script);
    println!(
        "  monte em x={monte_x:?} (cena autoral), variável inicial {inicial:?}, etiquetas {tags:?}"
    );
    if !autor_ok || monte_x != Some(6.0) || inicial != Some(Value::Int(42)) {
        return Err("as operações de cena do script não chegaram como esperado".into());
    }
    if !tags.is_some_and(|t| t.iter().any(|x| x == "medido")) {
        return Err("AddTag do script não chegou".into());
    }
    let fala = espera(Duration::from_secs(5), || {
        falas.try_recv().is_some_and(|e| e.tipo == "dialog.line")
    });
    println!(
        "  fala dialog.line {}; ação 'animar' com params {:?}",
        if fala.is_some() {
            "recebida"
        } else {
            "NÃO recebida"
        },
        acao
    );
    if fala.is_none() || acao.is_none_or(|p| p.get("clip") != Some(&Value::Text("acenar".into()))) {
        return Err("fala ou animação do script não chegou".into());
    }
    espera(Duration::from_secs(5), || {
        handle.with(|e| e.var("shm_vivas")).is_some()
    })
    .ok_or("o script não leu a memória compartilhada")?;
    let (shm_vivas, consistente, vivas_agora) = handle.with(|e| {
        (
            e.var("shm_vivas").and_then(|v| v.as_i64()).unwrap_or(0),
            e.var("shm_consistente"),
            e.world().sim.particles.alive_count() as i64,
        )
    });
    println!(
        "  o script leu a memória compartilhada (C#): {shm_vivas} partículas vivas (agora {vivas_agora}), quadro consistente {consistente:?}"
    );
    if (shm_vivas - vivas_agora).abs() > 300 || consistente != Some(Value::Bool(true)) {
        return Err("a leitura da memória compartilhada pelo C# não bate".into());
    }

    // 2. Recarga a quente com o jogo rodando.
    println!("\n[2] recarga a quente: alterar o .cs → efeito na variável de jogo");
    let mut tempos = Vec::new();
    for v in 2..=6 {
        std::thread::sleep(Duration::from_millis(300));
        escreve(&arquivo, &script(v))?;
        let dt = espera(Duration::from_secs(20), || versao(&handle) == Some(v))
            .ok_or(format!("a versão {v} não entrou em 20 s"))?;
        println!("  v{v}: {:.0} ms", dt.as_secs_f64() * 1000.0);
        tempos.push(dt.as_secs_f64() * 1000.0);
    }
    let (media, p50, max) = {
        let mut t = tempos.clone();
        let (m, p, _) = comum::estatisticas(&mut t);
        (m, p, t.iter().copied().fold(0.0, f64::max))
    };
    println!("  média {media:.0} ms, mediana {p50:.0} ms, pior {max:.0} ms (meta < 1000 ms)");

    // 3. Erro de compilação com arquivo e linha pelo gRPC.
    println!("\n[3] erro injetado na linha {LINHA_DO_ERRO}: diagnóstico por Scripts.GetStatus");
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let endereco = servidor.http_uri();
    let chave = servidor.chave();
    let t0 = Instant::now();
    escreve(&arquivo, &script_quebrado())?;
    let status = rt.block_on(async {
        let canal = tonic::transport::Channel::from_shared(endereco.clone())?
            .connect()
            .await?;
        let mut cliente = ScriptsClient::with_interceptor(canal, chave.clone());
        let fim = Instant::now() + Duration::from_secs(20);
        while Instant::now() < fim {
            let s = cliente.get_status(proto::Empty {}).await?.into_inner();
            if s.state == "error" {
                return Ok::<_, Box<dyn Error>>(Some(s));
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        Ok(None)
    })?;
    let status = status.ok_or("o erro não foi reportado em 20 s")?;
    println!(
        "  reportado em {:.0} ms:",
        t0.elapsed().as_secs_f64() * 1000.0
    );
    for d in &status.diagnostics {
        println!(
            "    {}({},{}): {} {}: {}",
            d.file, d.line, d.column, d.severity, d.code, d.message
        );
    }
    let achou = status.diagnostics.iter().any(|d| {
        d.severity == "error" && d.file.ends_with("Medidor.cs") && d.line == LINHA_DO_ERRO
    });
    if !achou {
        return Err(format!("nenhum erro em Medidor.cs linha {LINHA_DO_ERRO}").into());
    }
    drop(rt);
    let ainda = versao(&handle);
    println!("  a versão que estava rodando continua: versao_script = {ainda:?}");

    let t0 = Instant::now();
    escreve(&arquivo, &script(7))?;
    espera(Duration::from_secs(20), || {
        versao(&handle) == Some(7) && handle.with(|e| e.script_status().estado == "ok")
    })
    .ok_or("a correção não entrou")?;
    println!(
        "  corrigido: v7 rodando {:.0} ms depois de salvar, estado ok",
        t0.elapsed().as_secs_f64() * 1000.0
    );

    // 4. Desligar (o servidor encerra o host que ele subiu).
    espera(Duration::from_secs(5), || {
        handle.with(|e| e.var("ticks_medidor")).is_some()
    })
    .ok_or("o script não recebeu ticks")?;
    let ticks = handle.with(|e| e.var("ticks_medidor"));
    println!("\n[4] ticks chegando ao script (ticks_medidor = {ticks:?}); desligando");
    servidor.stop();
    handle.shutdown();
    if handle.with_mut(|e| e.script_host_running()) {
        return Err("o host de scripts ainda está rodando".into());
    }
    if max >= 1000.0 {
        println!("AVISO: alguma recarga passou de 1 s");
    }
    println!("tudo certo");
    Ok(())
}
