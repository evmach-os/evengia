namespace Evengia.Sdk;

/// <summary>
/// Comando de personagens sobre a navegação do núcleo. A caminhada continua sozinha depois da chamada e termina com um
/// evento <c>nav.arrived</c>, <c>nav.failed</c> ou <c>nav.stopped</c> (origem = o personagem).
/// </summary>
public sealed class AiApi
{
    private const string WalkAction = "andar_ate";

    private readonly EntitiesApi _entities;
    private readonly EffectsApi _effects;
    private readonly WeaponsApi _weapons;

    internal AiApi(EngineClient engine)
    {
        _entities = new EntitiesApi(engine);
        _effects = new EffectsApi(engine);
        _weapons = new WeaponsApi(engine);
    }

    /// <summary>Anda até um ponto, desviando de obstáculos.</summary>
    /// <param name="entity">Quem anda.</param>
    /// <param name="destination">Destino, m.</param>
    /// <param name="speed">Multiplicador de velocidade, 0,1..4.</param>
    /// <param name="arriveDistance">Distância em que conta como chegada, m (0 = a do núcleo).</param>
    public void WalkTo(string entity, Vec3 destination, float speed = 1f, float arriveDistance = 0f) =>
        _entities.Action(entity, WalkAction, ToPoint(destination, speed, arriveDistance));

    /// <summary>Versão assíncrona de <see cref="WalkTo(string, Vec3, float, float)"/>.</summary>
    public Task WalkToAsync(string entity, Vec3 destination, float speed = 1f, float arriveDistance = 0f, CancellationToken ct = default) =>
        _entities.ActionAsync(entity, WalkAction, ToPoint(destination, speed, arriveDistance), ct: ct);

    /// <summary>Anda até onde outra entidade está agora (não a acompanha: para isso, <see cref="Follow"/>).</summary>
    public void WalkTo(string entity, string target, float speed = 1f) =>
        _entities.Action(entity, WalkAction, ToEntity(target, speed));

    /// <summary>Versão assíncrona de <see cref="WalkTo(string, string, float)"/>.</summary>
    public Task WalkToAsync(string entity, string target, float speed = 1f, CancellationToken ct = default) =>
        _entities.ActionAsync(entity, WalkAction, ToEntity(target, speed), ct: ct);

    /// <summary>Segue outra entidade até <see cref="Stop"/> ou outra ordem.</summary>
    /// <param name="entity">Quem segue.</param>
    /// <param name="target">Quem é seguido.</param>
    /// <param name="distance">Distância em que para, m.</param>
    /// <param name="maxDistance">Distância em que volta a andar, m (0 = 2 m além de <paramref name="distance"/>).</param>
    /// <param name="speed">Multiplicador de velocidade, 0,1..4.</param>
    public void Follow(string entity, string target, float distance = 2f, float maxDistance = 0f, float speed = 1f) =>
        _entities.Action(entity, WalkAction, Following(target, distance, maxDistance, speed));

    /// <summary>Versão assíncrona de <see cref="Follow"/>.</summary>
    public Task FollowAsync(string entity, string target, float distance = 2f, float maxDistance = 0f, float speed = 1f, CancellationToken ct = default) =>
        _entities.ActionAsync(entity, WalkAction, Following(target, distance, maxDistance, speed), ct: ct);

    /// <summary>Para de andar ou de seguir.</summary>
    public void Stop(string entity) => _entities.Action(entity, WalkAction, Stopping());

    /// <summary>Versão assíncrona de <see cref="Stop"/>.</summary>
    public Task StopAsync(string entity, CancellationToken ct = default) => _entities.ActionAsync(entity, WalkAction, Stopping(), ct: ct);

    /// <summary>Vira o olhar para outra entidade.</summary>
    public void LookAt(string entity, string target) => _entities.Action(entity, "olhar", Looking(target));

    /// <summary>Versão assíncrona de <see cref="LookAt"/>.</summary>
    public Task LookAtAsync(string entity, string target, CancellationToken ct = default) =>
        _entities.ActionAsync(entity, "olhar", Looking(target), ct: ct);

    /// <summary>Avisa um grupo de inimigos, que passa a perseguir <paramref name="target"/>.</summary>
    /// <param name="group">Grupo declarado nos inimigos da cena (vazio = todos).</param>
    /// <param name="target">Quem perseguir.</param>
    public void AlertGroup(string group, string target) => _effects.Run(Effect.Alert(target, group ?? string.Empty));

    /// <summary>Versão assíncrona de <see cref="AlertGroup"/>.</summary>
    public Task AlertGroupAsync(string group, string target, CancellationToken ct = default) =>
        _effects.RunAsync([Effect.Alert(target, group ?? string.Empty)], ct: ct);

    /// <summary>Pede um ataque ao alvo com a arma empunhada, de onde está (não anda até ele); veja <see cref="WeaponsApi.Attack"/>.</summary>
    public CommandResult Attack(string entity, string target)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(target);
        return _weapons.Attack(entity, target);
    }

    /// <summary>Versão assíncrona de <see cref="Attack"/>.</summary>
    public Task<CommandResult> AttackAsync(string entity, string target, CancellationToken ct = default)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(target);
        return _weapons.AttackAsync(entity, target, ct);
    }

    private static Dictionary<string, object?> ToPoint(Vec3 destination, float speed, float arriveDistance)
    {
        var p = Params(("destino", destination), ("velocidade", speed));
        if (arriveDistance > 0f)
        {
            p["distancia"] = arriveDistance;
        }

        return p;
    }

    private static Dictionary<string, object?> ToEntity(string target, float speed)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(target);
        return Params(("alvo", target), ("velocidade", speed));
    }

    private static Dictionary<string, object?> Following(string target, float distance, float maxDistance, float speed)
    {
        var p = ToEntity(target, speed);
        p["seguir"] = true;
        p["distancia"] = distance;
        if (maxDistance > 0f)
        {
            p["max_distancia"] = maxDistance;
        }

        return p;
    }

    private static Dictionary<string, object?> Stopping() => Params(("parar", true));

    private static Dictionary<string, object?> Looking(string target)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(target);
        return Params(("alvo", target));
    }

    private static Dictionary<string, object?> Params(params (string Key, object? Value)[] values) =>
        values.ToDictionary(v => v.Key, v => v.Value, StringComparer.Ordinal);
}
