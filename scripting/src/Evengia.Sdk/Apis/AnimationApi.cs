using Proto = Evengia.Protocol.V1;

namespace Evengia.Sdk;

/// <summary>Animação dos corpos, com mistura por peso.</summary>
public sealed class AnimationApi
{
    private const string Service = "Animation";

    private readonly EngineClient _engine;

    internal AnimationApi(EngineClient engine) => _engine = engine;

    /// <summary>Toca um clipe no corpo da entidade.</summary>
    /// <param name="entity">Entidade com corpo.</param>
    /// <param name="clip">Nome do clipe (por exemplo <c>acenar</c>).</param>
    /// <param name="weight">Peso da mistura com a animação atual, 0..1.</param>
    /// <param name="speed">Velocidade de reprodução (1 = normal).</param>
    /// <param name="loop">Repete até outra animação.</param>
    public void Play(string entity, string clip, float weight = 1f, float speed = 1f, bool loop = false) =>
        _engine.Call(o => _engine.AnimationRpc.Play(Request(entity, clip, weight, speed, loop), o), $"animar \"{entity}\" com \"{clip}\"", Service);

    /// <summary>Versão assíncrona de <see cref="Play"/>.</summary>
    public Task PlayAsync(string entity, string clip, float weight = 1f, float speed = 1f, bool loop = false, CancellationToken ct = default) =>
        _engine.CallAsync(o => _engine.AnimationRpc.PlayAsync(Request(entity, clip, weight, speed, loop), o), $"animar \"{entity}\" com \"{clip}\"", ct, Service);

    private static Proto.PlayAnimationRequest Request(string entity, string clip, float weight, float speed, bool loop)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(entity);
        ArgumentException.ThrowIfNullOrWhiteSpace(clip);
        return new Proto.PlayAnimationRequest { Entity = entity, Clip = clip, Weight = Math.Clamp(weight, 0f, 1f), Speed = speed, Loop = loop };
    }
}
