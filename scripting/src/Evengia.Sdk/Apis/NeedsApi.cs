using Proto = Evengia.Protocol.V1;

namespace Evengia.Sdk;

/// <summary>Necessidade de uma entidade (fome, sede, fôlego...).</summary>
/// <param name="Id">Id.</param>
/// <param name="Name">Nome para exibir.</param>
/// <param name="Value">Valor.</param>
/// <param name="Max">Máximo.</param>
public sealed record Need(string Id, string Name, float Value, float Max)
{
    /// <summary>Fração, 0..1.</summary>
    public float Fraction => Max > 0f ? Math.Clamp(Value / Max, 0f, 1f) : 0f;
}

/// <summary>Necessidades declaradas na cena.</summary>
public sealed class NeedsApi
{
    private readonly EngineClient _engine;
    private readonly EffectsApi _effects;

    internal NeedsApi(EngineClient engine)
    {
        _engine = engine;
        _effects = new EffectsApi(engine);
    }

    /// <summary>Necessidades de uma entidade (vazia se ela não tem nenhuma).</summary>
    public IReadOnlyList<Need> List(string entity) =>
        ToList(_engine.Call(o => _engine.GameplayRpc.GetNeeds(GameplayCalls.Entity(entity), o), $"ler as necessidades de \"{entity}\"", GameplayCalls.Service));

    /// <summary>Versão assíncrona de <see cref="List"/>.</summary>
    public async Task<IReadOnlyList<Need>> ListAsync(string entity, CancellationToken ct = default) =>
        ToList(await _engine.CallAsync(o => _engine.GameplayRpc.GetNeedsAsync(GameplayCalls.Entity(entity), o), $"ler as necessidades de \"{entity}\"", ct, GameplayCalls.Service).ConfigureAwait(false));

    /// <summary>Uma necessidade da entidade, ou nulo se ela não a tem.</summary>
    public Need? Find(string entity, string need) => List(entity).FirstOrDefault(n => string.Equals(n.Id, need, StringComparison.Ordinal));

    /// <summary>Soma (ou tira, com valor negativo) de uma necessidade.</summary>
    public void Restore(string need, float amount) => _effects.Run(Effect.RestoreNeed(need, amount));

    /// <summary>Versão assíncrona de <see cref="Restore"/>.</summary>
    public Task RestoreAsync(string need, float amount, CancellationToken ct = default) =>
        _effects.RunAsync([Effect.RestoreNeed(need, amount)], ct: ct);

    private static IReadOnlyList<Need> ToList(Proto.NeedList list) =>
        list.Needs.Select(n => new Need(n.Id, n.Name, n.Value, n.Max)).ToList().AsReadOnly();
}
