using Evengia.Protocol.V1;
using Grpc.Core;

namespace Evengia.FakeEngine;

// Serviços gRPC do engine.proto (os do gameplay.proto estão em GameplayServices.cs): só repassam ao FakeWorld, que guarda o estado e lança os status do contrato.

internal sealed class EngineService(FakeWorld world) : Engine.EngineBase
{
    public override Task<EngineInfo> GetInfo(Empty request, ServerCallContext context) => Task.FromResult(world.Info());

    public override Task<Empty> Log(LogRequest request, ServerCallContext context)
    {
        world.Log(request);
        return Task.FromResult(new Empty());
    }

    public override Task<LogLines> GetLogs(GetLogsRequest request, ServerCallContext context) => Task.FromResult(world.GetLogs(request));
}

internal sealed class SimulationService(FakeWorld world) : Simulation.SimulationBase
{
    public override Task<SimState> GetState(Empty request, ServerCallContext context) => Task.FromResult(world.State());

    public override Task<SimState> Play(Empty request, ServerCallContext context) => Task.FromResult(world.Play());

    public override Task<SimState> Pause(Empty request, ServerCallContext context) => Task.FromResult(world.Pause());

    public override Task<SimState> Step(StepRequest request, ServerCallContext context) => Task.FromResult(world.Advance(request.Steps));

    public override Task<SimState> SetSpeed(SetSpeedRequest request, ServerCallContext context) => Task.FromResult(world.SetSpeed(request.Speed));

    public override Task<SimState> Rewind(RewindRequest request, ServerCallContext context) => Task.FromResult(world.Rewind(request.Steps));

    public override Task<FastForwardReply> FastForward(FastForwardRequest request, ServerCallContext context) => Task.FromResult(world.FastForward(request));

    public override Task<SimMetrics> GetMetrics(Empty request, ServerCallContext context) => Task.FromResult(world.Metrics());

    public override Task<ParticleBatch> ReadParticles(ReadParticlesRequest request, ServerCallContext context) => Task.FromResult(world.ReadParticles(request));

    public override Task<SharedMemoryInfo> OpenSharedMemory(Empty request, ServerCallContext context) => Task.FromResult(world.OpenSharedMemory());
}

internal sealed class EntitiesService(FakeWorld world) : Entities.EntitiesBase
{
    public override Task<EntityList> List(ListEntitiesRequest request, ServerCallContext context) => Task.FromResult(world.ListEntities(request));

    public override Task<Entity> Get(EntityRequest request, ServerCallContext context) => Task.FromResult(world.GetEntity(request.Id));

    public override Task<Entity> Move(MoveEntityRequest request, ServerCallContext context) => Task.FromResult(world.Move(request));

    public override Task<Empty> Despawn(EntityRequest request, ServerCallContext context)
    {
        world.Despawn(request.Id);
        return Task.FromResult(new Empty());
    }

    public override Task<BodyInfo> InspectBody(EntityRequest request, ServerCallContext context) => Task.FromResult(world.InspectBody(request.Id));

    public override Task<Empty> SendAction(ActionRequest request, ServerCallContext context)
    {
        world.SendAction(request);
        return Task.FromResult(new Empty());
    }

    public override Task<Empty> SetMuscles(MuscleRequest request, ServerCallContext context)
    {
        world.SetMuscles(request);
        return Task.FromResult(new Empty());
    }
}

internal sealed class SceneService(FakeWorld world) : Scene.SceneBase
{
    public override Task<ApplyOpsReply> ApplyOps(ApplyOpsRequest request, ServerCallContext context) => Task.FromResult(world.ApplyOps(request));

    public override Task<History> Undo(Empty request, ServerCallContext context) => Task.FromResult(world.Undo());

    public override Task<History> Redo(Empty request, ServerCallContext context) => Task.FromResult(world.Redo());

    public override Task<History> GetHistory(Empty request, ServerCallContext context) => Task.FromResult(world.GetHistory());

    public override Task<EngineInfo> Load(SceneFileRequest request, ServerCallContext context) => Task.FromResult(world.LoadScene(request.Path));

    public override Task<Empty> Save(SceneFileRequest request, ServerCallContext context)
    {
        world.SaveScene(request.Path);
        return Task.FromResult(new Empty());
    }

    public override Task<SceneText> GetText(Empty request, ServerCallContext context) => Task.FromResult(world.GetText());
}

internal sealed class CamerasService(FakeWorld world) : Cameras.CamerasBase
{
    public override Task<CameraList> List(Empty request, ServerCallContext context) => Task.FromResult(world.ListCameras());

    public override Task<Camera> Upsert(Camera request, ServerCallContext context) => Task.FromResult(world.UpsertCamera(request));

    public override Task<Camera> SetActive(SetActiveCameraRequest request, ServerCallContext context) => Task.FromResult(world.SetActiveCamera(request));
}

internal sealed class GameService(FakeWorld world) : Game.GameBase
{
    public override Task<Value> GetVar(VarRequest request, ServerCallContext context) => Task.FromResult(world.GetVar(request.Name));

    public override Task<Empty> SetVar(SetVarRequest request, ServerCallContext context)
    {
        world.SetVar(request);
        return Task.FromResult(new Empty());
    }

    public override Task<VarMap> GetVars(Empty request, ServerCallContext context) => Task.FromResult(world.GetVars());

    public override Task<ObjectiveList> GetObjectives(Empty request, ServerCallContext context) => Task.FromResult(world.GetObjectives());

    public override Task<Empty> FireEvent(FireEventRequest request, ServerCallContext context)
    {
        world.FireEvent(request);
        return Task.FromResult(new Empty());
    }

    public override Task<ConditionReply> Evaluate(ConditionRequest request, ServerCallContext context) => Task.FromResult(world.Evaluate(request.Expression));
}

internal sealed class SnapshotsService(FakeWorld world) : Snapshots.SnapshotsBase
{
    public override Task<SnapshotInfo> Save(SnapshotRequest request, ServerCallContext context) => Task.FromResult(world.SaveSnapshot(request.Name));

    public override Task<SimState> Load(SnapshotRequest request, ServerCallContext context) => Task.FromResult(world.LoadSnapshot(request.Name));

    public override Task<SnapshotList> List(Empty request, ServerCallContext context) => Task.FromResult(world.ListSnapshots());

    public override Task<Empty> StartReplayRecording(ReplayRequest request, ServerCallContext context)
    {
        world.StartRecording(request.Path);
        return Task.FromResult(new Empty());
    }

    public override Task<ReplayInfo> StopReplayRecording(Empty request, ServerCallContext context) => Task.FromResult(world.StopRecording());

    public override Task<ReplayInfo> PlayReplay(ReplayRequest request, ServerCallContext context) => Task.FromResult(world.PlayReplay(request.Path));
}

internal sealed class MediaService(FakeWorld world) : Media.MediaBase
{
    public override Task<Image> Screenshot(ScreenshotRequest request, ServerCallContext context) => Task.FromResult(world.Screenshot(request));
}

internal sealed class EventsService(FakeWorld world) : Events.EventsBase
{
    public override async Task Subscribe(SubscribeRequest request, IServerStreamWriter<GameEvent> responseStream, ServerCallContext context)
    {
        var sub = world.Subscribe(request);
        try
        {
            await foreach (var e in sub.Channel.Reader.ReadAllAsync(context.CancellationToken).ConfigureAwait(false))
            {
                await responseStream.WriteAsync(e, context.CancellationToken).ConfigureAwait(false);
            }
        }
        catch (OperationCanceledException)
        {
            // Cliente desconectou.
        }
        catch (IOException)
        {
            // Conexão caiu no meio da escrita.
        }
        finally
        {
            world.Unsubscribe(sub);
        }
    }
}

internal sealed class ScriptsService(FakeWorld world) : Scripts.ScriptsBase
{
    public override Task<Empty> ReportStatus(ScriptStatus request, ServerCallContext context)
    {
        world.ReportStatus(request);
        return Task.FromResult(new Empty());
    }

    public override Task<ScriptStatus> GetStatus(Empty request, ServerCallContext context) => Task.FromResult(world.GetScriptStatus());
}
