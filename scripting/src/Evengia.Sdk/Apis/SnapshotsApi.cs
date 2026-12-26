using Proto = Evengia.Protocol.V1;

namespace Evengia.Sdk;

/// <summary>Snapshot gravado (<c>*.evsnap</c>).</summary>
/// <param name="Name">Nome.</param>
/// <param name="Path">Caminho do arquivo.</param>
/// <param name="Step">Passo da simulação.</param>
/// <param name="WorldYears">Tempo do mundo nas eras, anos.</param>
/// <param name="SizeBytes">Tamanho, bytes.</param>
/// <param name="FormatVersion">Versão do formato.</param>
public sealed record SnapshotInfo(string Name, string Path, ulong Step, double WorldYears, ulong SizeBytes, uint FormatVersion)
{
    internal static SnapshotInfo FromProto(Proto.SnapshotInfo s) => new(s.Name, s.Path, s.Step, s.WorldYears, s.SizeBytes, s.FormatVersion);
}

/// <summary>Replay (<c>*.evreplay</c>).</summary>
/// <param name="Path">Caminho do arquivo.</param>
/// <param name="Seed">Semente.</param>
/// <param name="Steps">Passos gravados.</param>
/// <param name="FinalHash">Hash do estado no fim (compara execuções).</param>
public sealed record ReplayInfo(string Path, ulong Seed, ulong Steps, ulong FinalHash)
{
    internal static ReplayInfo FromProto(Proto.ReplayInfo r) => new(r.Path, r.Seed, r.Steps, r.FinalHash);
}

/// <summary>Snapshots (gravar, carregar, listar) e replays (gravar e reproduzir).</summary>
public sealed class SnapshotsApi
{
    private readonly EngineClient _engine;

    internal SnapshotsApi(EngineClient engine) => _engine = engine;

    /// <summary>Grava um snapshot com o nome dado.</summary>
    public SnapshotInfo Save(string name) =>
        SnapshotInfo.FromProto(_engine.Call(o => _engine.SnapshotsRpc.Save(Named(name), o), $"gravar o snapshot \"{name}\""));

    /// <summary>Versão assíncrona de <see cref="Save"/>.</summary>
    public async Task<SnapshotInfo> SaveAsync(string name, CancellationToken ct = default) =>
        SnapshotInfo.FromProto(await _engine.CallAsync(o => _engine.SnapshotsRpc.SaveAsync(Named(name), o), $"gravar o snapshot \"{name}\"", ct).ConfigureAwait(false));

    /// <summary>Carrega um snapshot e devolve o estado da simulação.</summary>
    public SimState Load(string name) =>
        SimState.FromProto(_engine.Call(o => _engine.SnapshotsRpc.Load(Named(name), o), $"carregar o snapshot \"{name}\""));

    /// <summary>Versão assíncrona de <see cref="Load"/>.</summary>
    public async Task<SimState> LoadAsync(string name, CancellationToken ct = default) =>
        SimState.FromProto(await _engine.CallAsync(o => _engine.SnapshotsRpc.LoadAsync(Named(name), o), $"carregar o snapshot \"{name}\"", ct).ConfigureAwait(false));

    /// <summary>Snapshots existentes.</summary>
    public IReadOnlyList<SnapshotInfo> List() =>
        ToList(_engine.Call(o => _engine.SnapshotsRpc.List(new Proto.Empty(), o), "listar snapshots"));

    /// <summary>Versão assíncrona de <see cref="List"/>.</summary>
    public async Task<IReadOnlyList<SnapshotInfo>> ListAsync(CancellationToken ct = default) =>
        ToList(await _engine.CallAsync(o => _engine.SnapshotsRpc.ListAsync(new Proto.Empty(), o), "listar snapshots", ct).ConfigureAwait(false));

    /// <summary>Começa a gravar um replay no caminho dado.</summary>
    public void StartRecording(string path) =>
        _engine.Call(o => _engine.SnapshotsRpc.StartReplayRecording(new Proto.ReplayRequest { Path = path }, o), $"gravar o replay \"{path}\"");

    /// <summary>Versão assíncrona de <see cref="StartRecording"/>.</summary>
    public Task StartRecordingAsync(string path, CancellationToken ct = default) =>
        _engine.CallAsync(o => _engine.SnapshotsRpc.StartReplayRecordingAsync(new Proto.ReplayRequest { Path = path }, o), $"gravar o replay \"{path}\"", ct);

    /// <summary>Termina a gravação do replay.</summary>
    public ReplayInfo StopRecording() =>
        ReplayInfo.FromProto(_engine.Call(o => _engine.SnapshotsRpc.StopReplayRecording(new Proto.Empty(), o), "terminar a gravação do replay"));

    /// <summary>Versão assíncrona de <see cref="StopRecording"/>.</summary>
    public async Task<ReplayInfo> StopRecordingAsync(CancellationToken ct = default) =>
        ReplayInfo.FromProto(await _engine.CallAsync(o => _engine.SnapshotsRpc.StopReplayRecordingAsync(new Proto.Empty(), o), "terminar a gravação do replay", ct).ConfigureAwait(false));

    /// <summary>Reproduz um replay. Prefira a versão assíncrona (pode demorar mais que o prazo síncrono).</summary>
    public ReplayInfo PlayReplay(string path) =>
        ReplayInfo.FromProto(_engine.Call(o => _engine.SnapshotsRpc.PlayReplay(new Proto.ReplayRequest { Path = path }, o), $"reproduzir o replay \"{path}\""));

    /// <summary>Versão assíncrona de <see cref="PlayReplay"/>.</summary>
    public async Task<ReplayInfo> PlayReplayAsync(string path, CancellationToken ct = default) =>
        ReplayInfo.FromProto(await _engine.CallAsync(o => _engine.SnapshotsRpc.PlayReplayAsync(new Proto.ReplayRequest { Path = path }, o), $"reproduzir o replay \"{path}\"", ct).ConfigureAwait(false));

    private static Proto.SnapshotRequest Named(string name)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(name);
        return new Proto.SnapshotRequest { Name = name };
    }

    private static IReadOnlyList<SnapshotInfo> ToList(Proto.SnapshotList list) =>
        list.Snapshots.Select(SnapshotInfo.FromProto).ToList().AsReadOnly();
}
