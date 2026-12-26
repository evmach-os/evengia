//! Tabela única das funções que os scripts chamam (docs/CONTRATO-SCRIPTS.md §2): uma linha por `rpc`
//! do proto, ligada à mesma implementação que atende o gRPC. Um teste a compara com o descritor.

use crate::grpc::Servico;
use crate::proto;
use prost::Message;
use std::future::Future;
use std::pin::Pin;
use tonic::{Request, Status};

type Futuro<'a> = Pin<Box<dyn Future<Output = Result<Vec<u8>, Status>> + Send + 'a>>;

/// Uma função da tabela.
pub(crate) struct Funcao {
    /// `Servico.Funcao`, como no proto (`Entities.Get`).
    pub nome: &'static str,
    /// Decodifica o pedido e prepara a chamada.
    pub chamar: for<'a> fn(&'a Servico, &[u8]) -> Result<Futuro<'a>, Status>,
}

macro_rules! tabela {
    ($($servico:literal, $modulo:ident :: $trait:ident {
        $($rpc:literal => $funcao:ident($pedido:ident),)*
    })*) => {
        /// Todas as funções, na ordem do proto.
        pub(crate) static TABELA: &[Funcao] = &[$($(Funcao {
            nome: concat!($servico, ".", $rpc),
            chamar: {
                fn chamar<'a>(s: &'a Servico, b: &[u8]) -> Result<Futuro<'a>, Status> {
                    let pedido = proto::$pedido::decode(b)
                        .map_err(|e| Status::invalid_argument(format!("pedido ilegível: {e}")))?;
                    Ok(Box::pin(async move {
                        let r = proto::$modulo::$trait::$funcao(s, Request::new(pedido)).await?;
                        Ok(r.into_inner().encode_to_vec())
                    }))
                }
                chamar
            },
        },)*)*];
    };
}

tabela! {
    "Engine", engine_server::Engine {
        "GetInfo" => get_info(Empty),
        "Log" => log(LogRequest),
        "GetLogs" => get_logs(GetLogsRequest),
    }
    "Simulation", simulation_server::Simulation {
        "GetState" => get_state(Empty),
        "Play" => play(Empty),
        "Pause" => pause(Empty),
        "Step" => step(StepRequest),
        "SetSpeed" => set_speed(SetSpeedRequest),
        "Rewind" => rewind(RewindRequest),
        "FastForward" => fast_forward(FastForwardRequest),
        "GetMetrics" => get_metrics(Empty),
        "ReadParticles" => read_particles(ReadParticlesRequest),
        "OpenSharedMemory" => open_shared_memory(Empty),
    }
    "Entities", entities_server::Entities {
        "List" => list(ListEntitiesRequest),
        "Get" => get(EntityRequest),
        "Move" => r#move(MoveEntityRequest),
        "Despawn" => despawn(EntityRequest),
        "InspectBody" => inspect_body(EntityRequest),
        "SendAction" => send_action(ActionRequest),
        "SetMuscles" => set_muscles(MuscleRequest),
    }
    "Scene", scene_server::Scene {
        "ApplyOps" => apply_ops(ApplyOpsRequest),
        "Undo" => undo(Empty),
        "Redo" => redo(Empty),
        "GetHistory" => get_history(Empty),
        "Load" => load(SceneFileRequest),
        "Save" => save(SceneFileRequest),
        "GetText" => get_text(Empty),
    }
    "Cameras", cameras_server::Cameras {
        "List" => list(Empty),
        "Upsert" => upsert(Camera),
        "SetActive" => set_active(SetActiveCameraRequest),
    }
    "Game", game_server::Game {
        "GetVar" => get_var(VarRequest),
        "SetVar" => set_var(SetVarRequest),
        "GetVars" => get_vars(Empty),
        "GetObjectives" => get_objectives(Empty),
        "FireEvent" => fire_event(FireEventRequest),
        "Evaluate" => evaluate(ConditionRequest),
    }
    "Snapshots", snapshots_server::Snapshots {
        "Save" => save(SnapshotRequest),
        "Load" => load(SnapshotRequest),
        "List" => list(Empty),
        "StartReplayRecording" => start_replay_recording(ReplayRequest),
        "StopReplayRecording" => stop_replay_recording(Empty),
        "PlayReplay" => play_replay(ReplayRequest),
    }
    "Media", media_server::Media {
        "Screenshot" => screenshot(ScreenshotRequest),
    }
    "Scripts", scripts_server::Scripts {
        "ReportStatus" => report_status(ScriptStatus),
        "GetStatus" => get_status(Empty),
    }
    "Input", input_server::Input {
        "GetState" => get_state(InputRequest),
        "GetBindings" => get_bindings(Empty),
    }
    "Audio", audio_server::Audio {
        "Play" => play(PlaySoundRequest),
        "Stop" => stop(StopSoundRequest),
        "SetMusic" => set_music(SetMusicRequest),
    }
    "Ui", ui_server::Ui {
        "Show" => show(UiRequest),
        "Hide" => hide(UiRequest),
        "GetScreens" => get_screens(Empty),
    }
    "Physics", physics_server::Physics {
        "Raycast" => raycast(RaycastRequest),
        "Overlap" => overlap(OverlapRequest),
        "GetBody" => get_body(EntityRequest),
        "ApplyImpulse" => apply_impulse(VectorRequest),
        "SetVelocity" => set_velocity(VectorRequest),
        "Teleport" => teleport(MoveEntityRequest),
    }
    "Animation", animation_server::Animation {
        "Play" => play(PlayAnimationRequest),
    }
    "Gameplay", gameplay_server::Gameplay {
        "GetCombat" => get_combat(EntityRequest),
        "GetNeeds" => get_needs(EntityRequest),
        "GetRecipes" => get_recipes(EntityRequest),
        "GetShop" => get_shop(ShopRequest),
        "GetRace" => get_race(RaceRequest),
        "GetInventory" => get_inventory(EntityRequest),
        "RunEffects" => run_effects(EffectsRequest),
        "Command" => command(CommandRequest),
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn toda_funcao_do_proto_esta_na_tabela() {
        let d = prost_types::FileDescriptorSet::decode(proto::DESCRITOR).expect("descritor");
        let do_proto: Vec<String> = d
            .file
            .iter()
            .filter(|f| f.package() == "evengia.v1")
            .flat_map(|f| &f.service)
            .flat_map(|s| {
                s.method
                    .iter()
                    .filter(|m| !m.server_streaming())
                    .map(move |m| format!("{}.{}", s.name(), m.name()))
            })
            .collect();
        let da_tabela: Vec<&str> = TABELA.iter().map(|f| f.nome).collect();
        assert_eq!(do_proto, da_tabela);
    }
}
