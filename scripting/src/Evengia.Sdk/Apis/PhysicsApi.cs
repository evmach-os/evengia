using Proto = Evengia.Protocol.V1;

namespace Evengia.Sdk;

/// <summary>O que um raio (ou uma esfera varrida) acertou.</summary>
/// <param name="Entity">Entidade atingida (vazio = cenário).</param>
/// <param name="Point">Ponto do contato, m.</param>
/// <param name="Normal">Normal da superfície.</param>
/// <param name="Distance">Distância desde a origem, m.</param>
/// <param name="Material">Material atingido (vazio se não se sabe).</param>
public sealed record RayHit(string Entity, Vec3 Point, Vec3 Normal, float Distance, string Material)
{
    internal static RayHit? FromProto(Proto.RaycastHit h) =>
        h.Hit ? new RayHit(h.Entity, ProtoMap.FromProto(h.Point), ProtoMap.FromProto(h.Normal), h.Distance, h.Material) : null;
}

/// <summary>Movimento de um corpo.</summary>
/// <param name="Velocity">Velocidade, m/s.</param>
/// <param name="Grounded">Apoiado no chão.</param>
/// <param name="Swimming">Nadando.</param>
public sealed record BodyMotion(Vec3 Velocity, bool Grounded, bool Swimming)
{
    internal static BodyMotion FromProto(Proto.BodyState b) => new(ProtoMap.FromProto(b.Velocity), b.Grounded, b.Swimming);
}

/// <summary>
/// Consultas e comandos de física. As que pedem um corpo falham com <see cref="EngineException"/> se a entidade não
/// existe ou não tem corpo.
/// </summary>
public sealed class PhysicsApi
{
    private const string Service = "Physics";

    private readonly EngineClient _engine;

    internal PhysicsApi(EngineClient engine) => _engine = engine;

    /// <summary>Lança um raio e devolve o primeiro acerto, ou nulo.</summary>
    /// <param name="origin">Origem, m.</param>
    /// <param name="direction">Direção (qualquer comprimento, menos zero).</param>
    /// <param name="distance">Alcance, m.</param>
    /// <param name="ignore">Entidades que o raio atravessa (em geral, quem atira).</param>
    public RayHit? Raycast(Vec3 origin, Vec3 direction, float distance, params IEnumerable<string> ignore) =>
        Cast(CastRequest(origin, direction, distance, 0f, ignore), "lançar um raio");

    /// <summary>Versão assíncrona de <see cref="Raycast"/>.</summary>
    public Task<RayHit?> RaycastAsync(Vec3 origin, Vec3 direction, float distance, IEnumerable<string>? ignore = null, CancellationToken ct = default) =>
        CastAsync(CastRequest(origin, direction, distance, 0f, ignore), "lançar um raio", ct);

    /// <summary>Varre uma esfera e devolve o primeiro acerto, ou nulo.</summary>
    /// <param name="origin">Centro inicial, m.</param>
    /// <param name="radius">Raio da esfera, m.</param>
    /// <param name="direction">Direção (qualquer comprimento, menos zero).</param>
    /// <param name="distance">Alcance, m.</param>
    /// <param name="ignore">Entidades que a esfera atravessa.</param>
    public RayHit? SphereCast(Vec3 origin, float radius, Vec3 direction, float distance, params IEnumerable<string> ignore)
    {
        ArgumentOutOfRangeException.ThrowIfNegativeOrZero(radius);
        return Cast(CastRequest(origin, direction, distance, radius, ignore), "varrer uma esfera");
    }

    /// <summary>Versão assíncrona de <see cref="SphereCast"/>.</summary>
    public Task<RayHit?> SphereCastAsync(Vec3 origin, float radius, Vec3 direction, float distance, IEnumerable<string>? ignore = null, CancellationToken ct = default)
    {
        ArgumentOutOfRangeException.ThrowIfNegativeOrZero(radius);
        return CastAsync(CastRequest(origin, direction, distance, radius, ignore), "varrer uma esfera", ct);
    }

    /// <summary>Entidades que tocam uma esfera.</summary>
    /// <param name="center">Centro, m.</param>
    /// <param name="radius">Raio, m.</param>
    /// <param name="tag">Só as que têm esta etiqueta (vazio = todas).</param>
    public IReadOnlyList<string> OverlapSphere(Vec3 center, float radius, string tag = "") => Overlap(SphereRequest(center, radius, tag));

    /// <summary>Versão assíncrona de <see cref="OverlapSphere"/>.</summary>
    public Task<IReadOnlyList<string>> OverlapSphereAsync(Vec3 center, float radius, string tag = "", CancellationToken ct = default) =>
        OverlapAsync(SphereRequest(center, radius, tag), ct);

    /// <summary>Entidades que tocam uma caixa alinhada aos eixos.</summary>
    /// <param name="center">Centro, m.</param>
    /// <param name="halfExtents">Meias dimensões, m.</param>
    /// <param name="tag">Só as que têm esta etiqueta (vazio = todas).</param>
    public IReadOnlyList<string> OverlapBox(Vec3 center, Vec3 halfExtents, string tag = "") => Overlap(BoxRequest(center, halfExtents, tag));

    /// <summary>Versão assíncrona de <see cref="OverlapBox"/>.</summary>
    public Task<IReadOnlyList<string>> OverlapBoxAsync(Vec3 center, Vec3 halfExtents, string tag = "", CancellationToken ct = default) =>
        OverlapAsync(BoxRequest(center, halfExtents, tag), ct);

    /// <summary>Velocidade e apoio do corpo.</summary>
    public BodyMotion Body(string entity) =>
        BodyMotion.FromProto(_engine.Call(o => _engine.PhysicsRpc.GetBody(new Proto.EntityRequest { Id = entity }, o), $"ler o movimento de \"{entity}\"", Service));

    /// <summary>Versão assíncrona de <see cref="Body"/>.</summary>
    public async Task<BodyMotion> BodyAsync(string entity, CancellationToken ct = default) =>
        BodyMotion.FromProto(await _engine.CallAsync(o => _engine.PhysicsRpc.GetBodyAsync(new Proto.EntityRequest { Id = entity }, o), $"ler o movimento de \"{entity}\"", ct, Service).ConfigureAwait(false));

    /// <summary>Está no chão?</summary>
    public bool IsGrounded(string entity) => Body(entity).Grounded;

    /// <summary>Velocidade, m/s.</summary>
    public Vec3 Velocity(string entity) => Body(entity).Velocity;

    /// <summary>Troca a velocidade do corpo, m/s.</summary>
    public void SetVelocity(string entity, Vec3 velocity) =>
        _engine.Call(o => _engine.PhysicsRpc.SetVelocity(Vector(entity, velocity), o), $"mudar a velocidade de \"{entity}\"", Service);

    /// <summary>Versão assíncrona de <see cref="SetVelocity"/>.</summary>
    public Task SetVelocityAsync(string entity, Vec3 velocity, CancellationToken ct = default) =>
        _engine.CallAsync(o => _engine.PhysicsRpc.SetVelocityAsync(Vector(entity, velocity), o), $"mudar a velocidade de \"{entity}\"", ct, Service);

    /// <summary>Aplica um impulso no corpo, N·s: a velocidade muda em impulso ÷ massa.</summary>
    public void ApplyImpulse(string entity, Vec3 impulse) =>
        _engine.Call(o => _engine.PhysicsRpc.ApplyImpulse(Vector(entity, impulse), o), $"aplicar impulso em \"{entity}\"", Service);

    /// <summary>Versão assíncrona de <see cref="ApplyImpulse"/>.</summary>
    public Task ApplyImpulseAsync(string entity, Vec3 impulse, CancellationToken ct = default) =>
        _engine.CallAsync(o => _engine.PhysicsRpc.ApplyImpulseAsync(Vector(entity, impulse), o), $"aplicar impulso em \"{entity}\"", ct, Service);

    /// <summary>Leva o corpo a outro lugar na hora, sem passar pelo caminho.</summary>
    public void Teleport(string entity, Transform transform) =>
        _engine.Call(o => _engine.PhysicsRpc.Teleport(TeleportRequest(entity, transform), o), $"teleportar \"{entity}\"", Service);

    /// <summary>Leva o corpo a <paramref name="position"/>, mantendo rotação e escala (lê a entidade antes).</summary>
    public void Teleport(string entity, Vec3 position)
    {
        var current = Entity.FromProto(_engine.Call(o => _engine.EntitiesRpc.Get(new Proto.EntityRequest { Id = entity }, o), $"teleportar \"{entity}\""));
        Teleport(entity, current.Transform.WithTranslation(position));
    }

    /// <summary>Versão assíncrona de <see cref="Teleport(string, Transform)"/>.</summary>
    public Task TeleportAsync(string entity, Transform transform, CancellationToken ct = default) =>
        _engine.CallAsync(o => _engine.PhysicsRpc.TeleportAsync(TeleportRequest(entity, transform), o), $"teleportar \"{entity}\"", ct, Service);

    /// <summary>Versão assíncrona de <see cref="Teleport(string, Vec3)"/>.</summary>
    public async Task TeleportAsync(string entity, Vec3 position, CancellationToken ct = default)
    {
        var current = Entity.FromProto(await _engine.CallAsync(o => _engine.EntitiesRpc.GetAsync(new Proto.EntityRequest { Id = entity }, o), $"teleportar \"{entity}\"", ct).ConfigureAwait(false));
        await TeleportAsync(entity, current.Transform.WithTranslation(position), ct).ConfigureAwait(false);
    }

    private RayHit? Cast(Proto.RaycastRequest request, string operation) =>
        RayHit.FromProto(_engine.Call(o => _engine.PhysicsRpc.Raycast(request, o), operation, Service));

    private async Task<RayHit?> CastAsync(Proto.RaycastRequest request, string operation, CancellationToken ct) =>
        RayHit.FromProto(await _engine.CallAsync(o => _engine.PhysicsRpc.RaycastAsync(request, o), operation, ct, Service).ConfigureAwait(false));

    private IReadOnlyList<string> Overlap(Proto.OverlapRequest request) =>
        _engine.Call(o => _engine.PhysicsRpc.Overlap(request, o), "procurar entidades na região", Service).Ids.ToList().AsReadOnly();

    private async Task<IReadOnlyList<string>> OverlapAsync(Proto.OverlapRequest request, CancellationToken ct) =>
        (await _engine.CallAsync(o => _engine.PhysicsRpc.OverlapAsync(request, o), "procurar entidades na região", ct, Service).ConfigureAwait(false)).Ids.ToList().AsReadOnly();

    private static Proto.RaycastRequest CastRequest(Vec3 origin, Vec3 direction, float distance, float radius, IEnumerable<string>? ignore)
    {
        var unit = direction.Normalized();
        if (unit == Vec3.Zero)
        {
            throw new ArgumentException("a direção do raio não pode ser zero", nameof(direction));
        }

        ArgumentOutOfRangeException.ThrowIfNegativeOrZero(distance);
        var request = new Proto.RaycastRequest { Origin = ProtoMap.ToProto(origin), Direction = ProtoMap.ToProto(unit), Distance = distance, Radius = radius };
        request.Ignore.AddRange(ignore ?? []);
        return request;
    }

    private static Proto.OverlapRequest SphereRequest(Vec3 center, float radius, string tag)
    {
        ArgumentOutOfRangeException.ThrowIfNegativeOrZero(radius);
        return new Proto.OverlapRequest { Center = ProtoMap.ToProto(center), Radius = radius, Tag = tag ?? string.Empty };
    }

    private static Proto.OverlapRequest BoxRequest(Vec3 center, Vec3 halfExtents, string tag)
    {
        if (!(halfExtents.X > 0 && halfExtents.Y > 0 && halfExtents.Z > 0))
        {
            throw new ArgumentException("as meias dimensões da caixa precisam ser positivas", nameof(halfExtents));
        }

        return new Proto.OverlapRequest { Center = ProtoMap.ToProto(center), HalfExtents = ProtoMap.ToProto(halfExtents), Tag = tag ?? string.Empty };
    }

    private static Proto.VectorRequest Vector(string entity, Vec3 vector)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(entity);
        return new Proto.VectorRequest { Entity = entity, Vector = ProtoMap.ToProto(vector) };
    }

    private static Proto.MoveEntityRequest TeleportRequest(string entity, Transform transform)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(entity);
        return new Proto.MoveEntityRequest { Id = entity, Transform = ProtoMap.ToProto(transform) };
    }
}
