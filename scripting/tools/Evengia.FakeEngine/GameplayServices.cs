using Evengia.Protocol.V1;
using Grpc.Core;

namespace Evengia.FakeEngine;

// Serviços gRPC do gameplay.proto: só repassam ao FakeWorld.

internal sealed class InputService(FakeWorld world) : Input.InputBase
{
    public override Task<InputState> GetState(InputRequest request, ServerCallContext context) => Task.FromResult(world.GetInput(request.Player));

    public override Task<BindingList> GetBindings(Empty request, ServerCallContext context) => Task.FromResult(FakeWorld.GetBindings());
}

internal sealed class AudioService(FakeWorld world) : Audio.AudioBase
{
    public override Task<Empty> Play(PlaySoundRequest request, ServerCallContext context)
    {
        world.PlaySound(request);
        return Task.FromResult(new Empty());
    }

    public override Task<Empty> Stop(StopSoundRequest request, ServerCallContext context)
    {
        world.StopSound(request);
        return Task.FromResult(new Empty());
    }

    public override Task<Empty> SetMusic(SetMusicRequest request, ServerCallContext context)
    {
        world.SetMusic(request.State);
        return Task.FromResult(new Empty());
    }
}

internal sealed class UiService(FakeWorld world) : Ui.UiBase
{
    public override Task<Empty> Show(UiRequest request, ServerCallContext context)
    {
        world.ShowScreen(request);
        return Task.FromResult(new Empty());
    }

    public override Task<Empty> Hide(UiRequest request, ServerCallContext context)
    {
        world.HideScreen(request.Screen);
        return Task.FromResult(new Empty());
    }

    public override Task<UiScreens> GetScreens(Empty request, ServerCallContext context) => Task.FromResult(world.GetScreens());
}

internal sealed class PhysicsService(FakeWorld world) : Physics.PhysicsBase
{
    public override Task<RaycastHit> Raycast(RaycastRequest request, ServerCallContext context) => Task.FromResult(world.Raycast(request));

    public override Task<EntityIds> Overlap(OverlapRequest request, ServerCallContext context) => Task.FromResult(world.Overlap(request));

    public override Task<BodyState> GetBody(EntityRequest request, ServerCallContext context) => Task.FromResult(world.GetBody(request.Id));

    public override Task<Empty> ApplyImpulse(VectorRequest request, ServerCallContext context)
    {
        world.ApplyImpulse(request);
        return Task.FromResult(new Empty());
    }

    public override Task<Empty> SetVelocity(VectorRequest request, ServerCallContext context)
    {
        world.SetVelocity(request);
        return Task.FromResult(new Empty());
    }

    public override Task<Empty> Teleport(MoveEntityRequest request, ServerCallContext context)
    {
        world.Teleport(request);
        return Task.FromResult(new Empty());
    }
}

internal sealed class AnimationService(FakeWorld world) : Animation.AnimationBase
{
    public override Task<Empty> Play(PlayAnimationRequest request, ServerCallContext context)
    {
        world.PlayAnimation(request);
        return Task.FromResult(new Empty());
    }
}

internal sealed class GameplayService(FakeWorld world) : Gameplay.GameplayBase
{
    public override Task<CombatState> GetCombat(EntityRequest request, ServerCallContext context) => Task.FromResult(world.GetCombat(request.Id));

    public override Task<NeedList> GetNeeds(EntityRequest request, ServerCallContext context) => Task.FromResult(world.GetNeeds(request.Id));

    public override Task<RecipeList> GetRecipes(EntityRequest request, ServerCallContext context) => Task.FromResult(world.GetRecipes(request.Id));

    public override Task<Shop> GetShop(ShopRequest request, ServerCallContext context) => Task.FromResult(world.GetShop(request));

    public override Task<Race> GetRace(RaceRequest request, ServerCallContext context) => Task.FromResult(world.GetRace(request.Race));

    public override Task<Inventory> GetInventory(EntityRequest request, ServerCallContext context) => Task.FromResult(world.GetInventory(request.Id));

    public override Task<Empty> RunEffects(EffectsRequest request, ServerCallContext context)
    {
        world.RunEffects(request);
        return Task.FromResult(new Empty());
    }

    public override Task<CommandReply> Command(CommandRequest request, ServerCallContext context) => Task.FromResult(world.Command(request));
}
