using Proto = Evengia.Protocol.V1;

namespace Evengia.Sdk;

/// <summary>
/// Som do jogo. O nome é o id declarado em <c>sons</c> nas regras da cena, um caminho <c>audio/...</c> ou uma receita de
/// síntese da engine (<c>tiro</c>, <c>explosao</c>, <c>coleta</c>...).
/// </summary>
public sealed class AudioApi
{
    private const string Service = "Audio";

    private readonly EngineClient _engine;

    internal AudioApi(EngineClient engine) => _engine = engine;

    /// <summary>Toca um som sem posição.</summary>
    /// <param name="sound">Som.</param>
    /// <param name="volume">Multiplicador do volume.</param>
    /// <param name="pitch">Multiplicador do tom.</param>
    public void Play(string sound, float volume = 1f, float pitch = 1f) => Send(Request(sound, string.Empty, null, volume, pitch));

    /// <summary>Versão assíncrona de <see cref="Play"/>.</summary>
    public Task PlayAsync(string sound, float volume = 1f, float pitch = 1f, CancellationToken ct = default) =>
        SendAsync(Request(sound, string.Empty, null, volume, pitch), ct);

    /// <summary>Toca um som que sai de uma entidade.</summary>
    public void PlayOn(string sound, string entity, float volume = 1f, float pitch = 1f)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(entity);
        Send(Request(sound, entity, null, volume, pitch));
    }

    /// <summary>Versão assíncrona de <see cref="PlayOn"/>.</summary>
    public Task PlayOnAsync(string sound, string entity, float volume = 1f, float pitch = 1f, CancellationToken ct = default)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(entity);
        return SendAsync(Request(sound, entity, null, volume, pitch), ct);
    }

    /// <summary>Toca um som num ponto do mundo.</summary>
    public void PlayAt(string sound, Vec3 position, float volume = 1f, float pitch = 1f) =>
        Send(Request(sound, string.Empty, position, volume, pitch));

    /// <summary>Versão assíncrona de <see cref="PlayAt"/>.</summary>
    public Task PlayAtAsync(string sound, Vec3 position, float volume = 1f, float pitch = 1f, CancellationToken ct = default) =>
        SendAsync(Request(sound, string.Empty, position, volume, pitch), ct);

    /// <summary>Para um som que repete.</summary>
    /// <param name="sound">Som.</param>
    /// <param name="entity">Entidade de onde ele sai (vazio = o som sem entidade).</param>
    public void Stop(string sound, string entity = "") =>
        _engine.Call(o => _engine.AudioRpc.Stop(StopRequest(sound, entity), o), $"parar o som \"{sound}\"", Service);

    /// <summary>Versão assíncrona de <see cref="Stop"/>.</summary>
    public Task StopAsync(string sound, string entity = "", CancellationToken ct = default) =>
        _engine.CallAsync(o => _engine.AudioRpc.StopAsync(StopRequest(sound, entity), o), $"parar o som \"{sound}\"", ct, Service);

    /// <summary>Força um estado de música (<c>exploracao</c>, <c>combate</c>...), acima das regras da cena.</summary>
    public void SetMusic(string state)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(state);
        Music(state);
    }

    /// <summary>Versão assíncrona de <see cref="SetMusic"/>.</summary>
    public Task SetMusicAsync(string state, CancellationToken ct = default)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(state);
        return MusicAsync(state, ct);
    }

    /// <summary>Devolve a escolha da música às regras da cena.</summary>
    public void ResetMusic() => Music(string.Empty);

    /// <summary>Versão assíncrona de <see cref="ResetMusic"/>.</summary>
    public Task ResetMusicAsync(CancellationToken ct = default) => MusicAsync(string.Empty, ct);

    private void Music(string state) =>
        _engine.Call(o => _engine.AudioRpc.SetMusic(new Proto.SetMusicRequest { State = state }, o), "escolher a música", Service);

    private Task MusicAsync(string state, CancellationToken ct) =>
        _engine.CallAsync(o => _engine.AudioRpc.SetMusicAsync(new Proto.SetMusicRequest { State = state }, o), "escolher a música", ct, Service);

    private void Send(Proto.PlaySoundRequest request) =>
        _engine.Call(o => _engine.AudioRpc.Play(request, o), $"tocar o som \"{request.Sound}\"", Service);

    private Task SendAsync(Proto.PlaySoundRequest request, CancellationToken ct) =>
        _engine.CallAsync(o => _engine.AudioRpc.PlayAsync(request, o), $"tocar o som \"{request.Sound}\"", ct, Service);

    private static Proto.PlaySoundRequest Request(string sound, string entity, Vec3? position, float volume, float pitch)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(sound);
        ArgumentOutOfRangeException.ThrowIfNegative(volume);
        ArgumentOutOfRangeException.ThrowIfNegativeOrZero(pitch);
        return new Proto.PlaySoundRequest
        {
            Sound = sound,
            Entity = entity,
            Position = position is { } p ? ProtoMap.ToProto(p) : null,
            Volume = volume,
            Pitch = pitch,
        };
    }

    private static Proto.StopSoundRequest StopRequest(string sound, string entity)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(sound);
        return new Proto.StopSoundRequest { Sound = sound, Entity = entity ?? string.Empty };
    }
}
