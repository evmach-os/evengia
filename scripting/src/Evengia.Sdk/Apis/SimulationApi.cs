using Proto = Evengia.Protocol.V1;

namespace Evengia.Sdk;

/// <summary>Estado da simulação.</summary>
/// <param name="Playing">Rodando (play) ou pausada.</param>
/// <param name="Step">Passo atual.</param>
/// <param name="Time">Tempo simulado, s.</param>
/// <param name="Speed">Multiplicador de tempo (1 = tempo real).</param>
/// <param name="Particles">Partículas.</param>
/// <param name="Constraints">Restrições.</param>
/// <param name="Bodies">Corpos.</param>
/// <param name="StateHash">Hash do estado (compara execuções bit a bit).</param>
/// <param name="WorldYears">Tempo do mundo nas eras, anos simulados.</param>
/// <param name="HourOfDay">Hora do dia, 0..24.</param>
/// <param name="DayOfYear">Dia do ano, 0..365.</param>
public sealed record SimState(
    bool Playing,
    ulong Step,
    double Time,
    float Speed,
    uint Particles,
    uint Constraints,
    uint Bodies,
    ulong StateHash,
    double WorldYears,
    float HourOfDay,
    float DayOfYear)
{
    internal static SimState FromProto(Proto.SimState s) => new(
        s.Playing, s.Step, s.TimeS, s.Speed, s.Particles, s.Constraints, s.Bodies, s.StateHash, s.WorldYears, s.HourOfDay, s.DayOfYear);
}

/// <summary>Métricas da simulação.</summary>
/// <param name="TotalMass">Massa total, kg.</param>
/// <param name="KineticEnergy">Energia cinética, J.</param>
/// <param name="PotentialEnergy">Energia potencial, J.</param>
/// <param name="ThermalEnergy">Energia térmica, J.</param>
/// <param name="StepMs">Custo do último passo, ms.</param>
/// <param name="Particles">Partículas.</param>
/// <param name="ActiveRegions">Regiões ativas (detalhe total).</param>
/// <param name="ReducedRegions">Regiões reduzidas.</param>
/// <param name="AggregatedRegions">Regiões agregadas.</param>
public sealed record SimMetrics(
    double TotalMass,
    double KineticEnergy,
    double PotentialEnergy,
    double ThermalEnergy,
    double StepMs,
    uint Particles,
    uint ActiveRegions,
    uint ReducedRegions,
    uint AggregatedRegions)
{
    internal static SimMetrics FromProto(Proto.SimMetrics m) => new(
        m.TotalMass, m.KineticEnergy, m.PotentialEnergy, m.ThermalEnergy, m.StepMs, m.Particles, m.ActiveRegions, m.ReducedRegions, m.AggregatedRegions);
}

/// <summary>Resultado de acelerar as eras.</summary>
/// <param name="State">Estado ao fim.</param>
/// <param name="WallSeconds">Tempo real gasto, s.</param>
/// <param name="Snapshot">Snapshot gravado ao fim (vazio se não pediu).</param>
public sealed record FastForwardResult(SimState State, double WallSeconds, string Snapshot);

/// <summary>Lote de partículas lido por gRPC (para lotes grandes, prefira <see cref="SimulationApi.ReadSharedParticles"/>).</summary>
/// <param name="Ids">Ids das partículas.</param>
/// <param name="Positions">Posições intercaladas x, y, z (3 por partícula), m.</param>
/// <param name="Materials">Material de cada partícula.</param>
/// <param name="Temperatures">Temperatura de cada partícula, °C.</param>
/// <param name="Moistures">Umidade de cada partícula, 0..1.</param>
public sealed record ParticleBatch(
    IReadOnlyList<uint> Ids,
    IReadOnlyList<float> Positions,
    IReadOnlyList<string> Materials,
    IReadOnlyList<float> Temperatures,
    IReadOnlyList<float> Moistures)
{
    /// <summary>Quantidade de partículas.</summary>
    public int Count => Ids.Count;

    /// <summary>Posição da partícula de índice <paramref name="i"/> no lote.</summary>
    public Vec3 PositionOf(int i) => new(Positions[3 * i], Positions[(3 * i) + 1], Positions[(3 * i) + 2]);
}

/// <summary>Arquivo de memória compartilhada anunciado pelo núcleo.</summary>
/// <param name="Path">Caminho do arquivo mapeado.</param>
/// <param name="SizeBytes">Tamanho, bytes.</param>
/// <param name="LayoutVersion">Versão do layout (docs/CONTRACTS.md §8.2).</param>
public sealed record SharedMemoryInfo(string Path, ulong SizeBytes, uint LayoutVersion);

/// <summary>Simulação: estado, controle do tempo, eras e leitura de partículas.</summary>
public sealed class SimulationApi
{
    private readonly EngineClient _engine;

    internal SimulationApi(EngineClient engine) => _engine = engine;

    /// <summary>Estado atual.</summary>
    public SimState State() => Sim(o => _engine.SimulationRpc.GetState(new Proto.Empty(), o), "ler o estado da simulação");

    /// <summary>Versão assíncrona de <see cref="State"/>.</summary>
    public Task<SimState> StateAsync(CancellationToken ct = default) =>
        SimAsync(o => _engine.SimulationRpc.GetStateAsync(new Proto.Empty(), o), "ler o estado da simulação", ct);

    /// <summary>Põe a simulação para rodar.</summary>
    public SimState Play() => Sim(o => _engine.SimulationRpc.Play(new Proto.Empty(), o), "dar play");

    /// <summary>Versão assíncrona de <see cref="Play"/>.</summary>
    public Task<SimState> PlayAsync(CancellationToken ct = default) =>
        SimAsync(o => _engine.SimulationRpc.PlayAsync(new Proto.Empty(), o), "dar play", ct);

    /// <summary>Pausa a simulação.</summary>
    public SimState Pause() => Sim(o => _engine.SimulationRpc.Pause(new Proto.Empty(), o), "pausar");

    /// <summary>Versão assíncrona de <see cref="Pause"/>.</summary>
    public Task<SimState> PauseAsync(CancellationToken ct = default) =>
        SimAsync(o => _engine.SimulationRpc.PauseAsync(new Proto.Empty(), o), "pausar", ct);

    /// <summary>Avança <paramref name="steps"/> passos (com a simulação pausada).</summary>
    public SimState Step(uint steps = 1) =>
        Sim(o => _engine.SimulationRpc.Step(new Proto.StepRequest { Steps = steps }, o), "avançar passos");

    /// <summary>Versão assíncrona de <see cref="Step"/>.</summary>
    public Task<SimState> StepAsync(uint steps = 1, CancellationToken ct = default) =>
        SimAsync(o => _engine.SimulationRpc.StepAsync(new Proto.StepRequest { Steps = steps }, o), "avançar passos", ct);

    /// <summary>Muda o multiplicador de tempo (1 = tempo real, 0,5 = câmera lenta).</summary>
    public SimState SetSpeed(float speed) =>
        Sim(o => _engine.SimulationRpc.SetSpeed(new Proto.SetSpeedRequest { Speed = speed }, o), "mudar a velocidade");

    /// <summary>Versão assíncrona de <see cref="SetSpeed"/>.</summary>
    public Task<SimState> SetSpeedAsync(float speed, CancellationToken ct = default) =>
        SimAsync(o => _engine.SimulationRpc.SetSpeedAsync(new Proto.SetSpeedRequest { Speed = speed }, o), "mudar a velocidade", ct);

    /// <summary>Volta <paramref name="steps"/> passos (usa os snapshots automáticos do editor).</summary>
    public SimState Rewind(uint steps) =>
        Sim(o => _engine.SimulationRpc.Rewind(new Proto.RewindRequest { Steps = steps }, o), "voltar passos");

    /// <summary>Versão assíncrona de <see cref="Rewind"/>.</summary>
    public Task<SimState> RewindAsync(uint steps, CancellationToken ct = default) =>
        SimAsync(o => _engine.SimulationRpc.RewindAsync(new Proto.RewindRequest { Steps = steps }, o), "voltar passos", ct);

    /// <summary>
    /// Acelera as eras: avança o mundo agregado por <paramref name="years"/> anos simulados. Pode demorar: dentro do
    /// <c>OnTick</c>, prefira <see cref="FastForwardAsync"/> (a versão síncrona respeita o prazo curto).
    /// </summary>
    /// <param name="years">Anos simulados.</param>
    /// <param name="snapshotName">Grava um snapshot com esse nome ao fim (nulo = não grava).</param>
    public FastForwardResult FastForward(double years, string? snapshotName = null) =>
        ToResult(_engine.Call(o => _engine.SimulationRpc.FastForward(FastForwardRequest(years, snapshotName), o), "acelerar as eras"));

    /// <summary>Versão assíncrona de <see cref="FastForward"/>.</summary>
    public async Task<FastForwardResult> FastForwardAsync(double years, string? snapshotName = null, CancellationToken ct = default) =>
        ToResult(await _engine.CallAsync(o => _engine.SimulationRpc.FastForwardAsync(FastForwardRequest(years, snapshotName), o), "acelerar as eras", ct).ConfigureAwait(false));

    /// <summary>Métricas (massa, energias, custo do passo, regiões).</summary>
    public SimMetrics Metrics() =>
        SimMetrics.FromProto(_engine.Call(o => _engine.SimulationRpc.GetMetrics(new Proto.Empty(), o), "ler as métricas"));

    /// <summary>Versão assíncrona de <see cref="Metrics"/>.</summary>
    public async Task<SimMetrics> MetricsAsync(CancellationToken ct = default) =>
        SimMetrics.FromProto(await _engine.CallAsync(o => _engine.SimulationRpc.GetMetricsAsync(new Proto.Empty(), o), "ler as métricas", ct).ConfigureAwait(false));

    /// <summary>Lê partículas por gRPC (dentro da caixa, se dada).</summary>
    /// <param name="min">Canto mínimo da caixa (nulo = sem caixa).</param>
    /// <param name="max">Canto máximo da caixa (nulo = sem caixa).</param>
    /// <param name="limit">Máximo de partículas (0 = sem limite).</param>
    public ParticleBatch ReadParticles(Vec3? min = null, Vec3? max = null, uint limit = 0) =>
        ToBatch(_engine.Call(o => _engine.SimulationRpc.ReadParticles(ParticlesRequest(min, max, limit), o), "ler partículas"));

    /// <summary>Versão assíncrona de <see cref="ReadParticles"/>.</summary>
    public async Task<ParticleBatch> ReadParticlesAsync(Vec3? min = null, Vec3? max = null, uint limit = 0, CancellationToken ct = default) =>
        ToBatch(await _engine.CallAsync(o => _engine.SimulationRpc.ReadParticlesAsync(ParticlesRequest(min, max, limit), o), "ler partículas", ct).ConfigureAwait(false));

    /// <summary>Caminho e tamanho do arquivo de memória compartilhada das partículas.</summary>
    public SharedMemoryInfo OpenSharedMemory()
    {
        var info = _engine.Call(o => _engine.SimulationRpc.OpenSharedMemory(new Proto.Empty(), o), "abrir a memória compartilhada");
        return new SharedMemoryInfo(info.Path, info.SizeBytes, info.LayoutVersion);
    }

    /// <summary>Versão assíncrona de <see cref="OpenSharedMemory"/>.</summary>
    public async Task<SharedMemoryInfo> OpenSharedMemoryAsync(CancellationToken ct = default)
    {
        var info = await _engine.CallAsync(o => _engine.SimulationRpc.OpenSharedMemoryAsync(new Proto.Empty(), o), "abrir a memória compartilhada", ct).ConfigureAwait(false);
        return new SharedMemoryInfo(info.Path, info.SizeBytes, info.LayoutVersion);
    }

    /// <summary>
    /// Leitura em massa pela memória compartilhada (posições, temperaturas e materiais de todas as partículas), sem
    /// passar pelo gRPC. Para ler muitas vezes, guarde um <see cref="SharedMemoryReader"/>.
    /// </summary>
    public SharedParticles ReadSharedParticles()
    {
        var info = OpenSharedMemory();
        using var reader = SharedMemoryReader.Open(info.Path);
        return reader.Read();
    }

    private SimState Sim(Func<Grpc.Core.CallOptions, Proto.SimState> call, string what) => SimState.FromProto(_engine.Call(call, what));

    private async Task<SimState> SimAsync(Func<Grpc.Core.CallOptions, Grpc.Core.AsyncUnaryCall<Proto.SimState>> call, string what, CancellationToken ct) =>
        SimState.FromProto(await _engine.CallAsync(call, what, ct).ConfigureAwait(false));

    private static Proto.FastForwardRequest FastForwardRequest(double years, string? snapshotName) =>
        new() { Years = years, SnapshotName = snapshotName ?? string.Empty };

    private static FastForwardResult ToResult(Proto.FastForwardReply r) =>
        new(SimState.FromProto(r.State ?? new Proto.SimState()), r.WallSeconds, r.Snapshot);

    private static Proto.ReadParticlesRequest ParticlesRequest(Vec3? min, Vec3? max, uint limit)
    {
        var request = new Proto.ReadParticlesRequest { Limit = limit };
        if (min is { } a && max is { } b)
        {
            request.Min = ProtoMap.ToProto(a);
            request.Max = ProtoMap.ToProto(b);
        }
        else if (min.HasValue != max.HasValue)
        {
            throw new ArgumentException("a caixa precisa dos dois cantos (min e max) ou de nenhum");
        }

        return request;
    }

    private static ParticleBatch ToBatch(Proto.ParticleBatch b) => new(
        b.Ids.ToArray(), b.Positions.ToArray(), b.Materials.ToArray(), b.Temperatures.ToArray(), b.Moistures.ToArray());
}
