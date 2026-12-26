using Proto = Evengia.Protocol.V1;

namespace Evengia.Sdk;

/// <summary>Situação de um corredor.</summary>
/// <param name="Entity">Entidade.</param>
/// <param name="Place">Posição (1 = primeiro).</param>
/// <param name="Lap">Volta atual (a partir de 1).</param>
/// <param name="NextPoint">Próximo ponto de volta.</param>
/// <param name="BestLapS">Melhor volta, s (nulo = nenhuma completa).</param>
/// <param name="FinishS">Tempo final, s (nulo = ainda correndo).</param>
public sealed record Racer(string Entity, uint Place, uint Lap, uint NextPoint, double? BestLapS, double? FinishS)
{
    /// <summary>Já chegou?</summary>
    public bool Finished => FinishS is not null;
}

/// <summary>Corrida.</summary>
/// <param name="Id">Id.</param>
/// <param name="Laps">Voltas.</param>
/// <param name="CountdownS">Contagem regressiva que falta, s (0 = largou).</param>
/// <param name="TimeS">Tempo desde a largada, s.</param>
/// <param name="Racers">Corredores, do primeiro ao último.</param>
public sealed record RaceState(string Id, uint Laps, double CountdownS, double TimeS, IReadOnlyList<Racer> Racers)
{
    /// <summary>O corredor dessa entidade, ou nulo.</summary>
    public Racer? this[string entity] => Racers.FirstOrDefault(r => string.Equals(r.Entity, entity, StringComparison.Ordinal));

    /// <summary>Todos já chegaram?</summary>
    public bool Finished => Racers.Count > 0 && Racers.All(r => r.Finished);

    // Tempo zero ou negativo no contrato = ainda não há.
    internal static RaceState FromProto(Proto.Race r) => new(
        r.Id,
        r.Laps,
        r.CountdownS,
        r.TimeS,
        r.Racers.Select(c => new Racer(c.Entity, c.Place, c.Lap, c.NextPoint, c.BestLapS > 0 ? c.BestLapS : null, c.FinishS > 0 ? c.FinishS : null)).ToList().AsReadOnly());
}

/// <summary>Corridas por pontos de volta declaradas na cena.</summary>
public sealed class RaceApi
{
    private readonly EngineClient _engine;

    internal RaceApi(EngineClient engine) => _engine = engine;

    /// <summary>Situação de uma corrida que já largou (ou está na contagem).</summary>
    /// <exception cref="EngineException">Não existe ou ainda não largou (<see cref="EngineErrorKind.NotFound"/>).</exception>
    public RaceState State(string race) =>
        RaceState.FromProto(_engine.Call(o => _engine.GameplayRpc.GetRace(Request(race), o), $"ler a corrida \"{race}\"", GameplayCalls.Service));

    /// <summary>Versão assíncrona de <see cref="State"/>.</summary>
    public async Task<RaceState> StateAsync(string race, CancellationToken ct = default) =>
        RaceState.FromProto(await _engine.CallAsync(o => _engine.GameplayRpc.GetRaceAsync(Request(race), o), $"ler a corrida \"{race}\"", ct, GameplayCalls.Service).ConfigureAwait(false));

    /// <summary>Situação de uma corrida, ou nulo se ela não existe ou ainda não largou.</summary>
    public RaceState? Find(string race)
    {
        try
        {
            return State(race);
        }
        catch (EngineException ex) when (ex.IsNotFound)
        {
            return null;
        }
    }

    /// <summary>Versão assíncrona de <see cref="Find"/>.</summary>
    public async Task<RaceState?> FindAsync(string race, CancellationToken ct = default)
    {
        try
        {
            return await StateAsync(race, ct).ConfigureAwait(false);
        }
        catch (EngineException ex) when (ex.IsNotFound)
        {
            return null;
        }
    }

    /// <summary>Larga uma corrida, pela contagem regressiva dela. Se já estava correndo, recomeça do zero.</summary>
    public CommandResult Start(string race) => _engine.Command("jogo.largar", string.Empty, string.Empty, ("corrida", Request(race).Race));

    /// <summary>Versão assíncrona de <see cref="Start"/>.</summary>
    public Task<CommandResult> StartAsync(string race, CancellationToken ct = default) =>
        _engine.CommandAsync(ct, "jogo.largar", string.Empty, string.Empty, ("corrida", Request(race).Race));

    private static Proto.RaceRequest Request(string race)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(race);
        return new Proto.RaceRequest { Race = race };
    }
}
