using Proto = Evengia.Protocol.V1;

namespace Evengia.Sdk;

/// <summary>Entidade da cena (corpo, asset, prefab, câmera, gatilho, NPC, jogador...).</summary>
/// <param name="Id">Id único na cena.</param>
/// <param name="Name">Nome para exibir.</param>
/// <param name="Kind">Tipo: body, asset, generator, sdf, prefab, camera, trigger, spawn, source, npc ou player.</param>
/// <param name="Transform">Posição, rotação e escala.</param>
/// <param name="Alive">Viva (corpos) ou ativa.</param>
/// <param name="Health">Saúde.</param>
/// <param name="Tags">Etiquetas.</param>
/// <param name="Props">Propriedades (bool, long, double, string, Vec3 ou lista).</param>
public sealed record Entity(
    string Id,
    string Name,
    string Kind,
    Transform Transform,
    bool Alive,
    double Health,
    IReadOnlyList<string> Tags,
    IReadOnlyDictionary<string, object?> Props)
{
    /// <summary>Posição (atalho para <c>Transform.Translation</c>).</summary>
    public Vec3 Position => Transform.Translation;

    /// <summary>Tem a etiqueta?</summary>
    public bool HasTag(string tag) => Tags.Contains(tag, StringComparer.Ordinal);

    /// <summary>Lê uma propriedade convertida, ou <paramref name="defaultValue"/> se não existir.</summary>
    public T Prop<T>(string key, T defaultValue) =>
        Props.TryGetValue(key, out var value) && value is not null ? ValueConvert.To<T>(value) : defaultValue;

    internal static Entity FromProto(Proto.Entity e) => new(
        e.Id,
        e.Name,
        e.Kind,
        ProtoMap.FromProto(e.Transform),
        e.Alive,
        e.Health,
        e.Tags.ToList().AsReadOnly(),
        ProtoMap.FromProto(e.Props).AsReadOnly());
}

/// <summary>Estado do corpo simulado de uma entidade (esqueleto e músculos).</summary>
/// <param name="Entity">Id da entidade.</param>
/// <param name="Bones">Ossos.</param>
/// <param name="Muscles">Músculos (a ordem vale para <see cref="EntitiesApi.SetMuscles(string, IReadOnlyList{float})"/>).</param>
/// <param name="Activations">Ativação de cada músculo, 0..1.</param>
/// <param name="Tensions">Tensão de cada músculo, N.</param>
/// <param name="JointAngles">Ângulos das articulações, rad.</param>
/// <param name="CenterOfMass">Centro de massa, m.</param>
/// <param name="Pain">Dor, 0..1.</param>
/// <param name="Temperature">Temperatura do corpo, °C.</param>
/// <param name="Grounded">Apoiado no chão.</param>
public sealed record BodyInfo(
    string Entity,
    IReadOnlyList<string> Bones,
    IReadOnlyList<string> Muscles,
    IReadOnlyList<float> Activations,
    IReadOnlyList<float> Tensions,
    IReadOnlyList<float> JointAngles,
    Vec3 CenterOfMass,
    float Pain,
    float Temperature,
    bool Grounded)
{
    internal static BodyInfo FromProto(Proto.BodyInfo b) => new(
        b.Entity,
        b.Bones.ToArray(),
        b.Muscles.ToArray(),
        b.Activations.ToArray(),
        b.Tensions.ToArray(),
        b.JointAngles.ToArray(),
        ProtoMap.FromProto(b.CenterOfMass),
        b.Pain,
        b.Temperature,
        b.Grounded);
}

/// <summary>
/// Entidades: listar, obter, mover, remover, inspecionar o corpo, mandar ações nomeadas (as mesmas do jogador:
/// <c>andar</c>, <c>pular</c>, <c>interagir</c>, <c>mirar</c>...), tocar animações e ativar músculos.
/// </summary>
public sealed class EntitiesApi
{
    /// <summary>Ação nomeada que toca uma animação (o clipe vira alvo dos músculos do corpo simulado).</summary>
    public const string AnimateAction = "animar";

    private readonly EngineClient _engine;

    internal EntitiesApi(EngineClient engine) => _engine = engine;

    /// <summary>Lista as entidades, opcionalmente filtradas por tipo e etiqueta.</summary>
    /// <param name="kind">Tipo (vazio = todos).</param>
    /// <param name="tag">Etiqueta (vazio = todas).</param>
    public IReadOnlyList<Entity> List(string kind = "", string tag = "") =>
        ToList(_engine.Call(o => _engine.EntitiesRpc.List(ListRequest(kind, tag), o), "listar entidades"));

    /// <summary>Versão assíncrona de <see cref="List"/>.</summary>
    public async Task<IReadOnlyList<Entity>> ListAsync(string kind = "", string tag = "", CancellationToken ct = default) =>
        ToList(await _engine.CallAsync(o => _engine.EntitiesRpc.ListAsync(ListRequest(kind, tag), o), "listar entidades", ct).ConfigureAwait(false));

    /// <summary>Obtém uma entidade.</summary>
    /// <exception cref="EngineException">Não existe (<see cref="EngineErrorKind.NotFound"/>) ou outra falha.</exception>
    public Entity Get(string id) =>
        Entity.FromProto(_engine.Call(o => _engine.EntitiesRpc.Get(new Proto.EntityRequest { Id = id }, o), $"obter a entidade \"{id}\""));

    /// <summary>Versão assíncrona de <see cref="Get"/>.</summary>
    public async Task<Entity> GetAsync(string id, CancellationToken ct = default) =>
        Entity.FromProto(await _engine.CallAsync(o => _engine.EntitiesRpc.GetAsync(new Proto.EntityRequest { Id = id }, o), $"obter a entidade \"{id}\"", ct).ConfigureAwait(false));

    /// <summary>Obtém uma entidade, ou nulo se ela não existe.</summary>
    public Entity? Find(string id)
    {
        try
        {
            return Get(id);
        }
        catch (EngineException ex) when (ex.IsNotFound)
        {
            return null;
        }
    }

    /// <summary>Versão assíncrona de <see cref="Find"/>.</summary>
    public async Task<Entity?> FindAsync(string id, CancellationToken ct = default)
    {
        try
        {
            return await GetAsync(id, ct).ConfigureAwait(false);
        }
        catch (EngineException ex) when (ex.IsNotFound)
        {
            return null;
        }
    }

    /// <summary>Muda posição, rotação e escala de uma entidade.</summary>
    public Entity Move(string id, Transform transform) =>
        Entity.FromProto(_engine.Call(o => _engine.EntitiesRpc.Move(MoveRequest(id, transform), o), $"mover a entidade \"{id}\""));

    /// <summary>Versão assíncrona de <see cref="Move(string, Transform)"/>.</summary>
    public async Task<Entity> MoveAsync(string id, Transform transform, CancellationToken ct = default) =>
        Entity.FromProto(await _engine.CallAsync(o => _engine.EntitiesRpc.MoveAsync(MoveRequest(id, transform), o), $"mover a entidade \"{id}\"", ct).ConfigureAwait(false));

    /// <summary>Leva a entidade para <paramref name="position"/>, mantendo rotação e escala.</summary>
    public Entity MoveTo(string id, Vec3 position) => Move(id, Get(id).Transform.WithTranslation(position));

    /// <summary>Versão assíncrona de <see cref="MoveTo"/>.</summary>
    public async Task<Entity> MoveToAsync(string id, Vec3 position, CancellationToken ct = default)
    {
        var current = await GetAsync(id, ct).ConfigureAwait(false);
        return await MoveAsync(id, current.Transform.WithTranslation(position), ct).ConfigureAwait(false);
    }

    /// <summary>Remove a entidade do mundo.</summary>
    public void Despawn(string id) =>
        _engine.Call(o => _engine.EntitiesRpc.Despawn(new Proto.EntityRequest { Id = id }, o), $"remover a entidade \"{id}\"");

    /// <summary>Versão assíncrona de <see cref="Despawn"/>.</summary>
    public Task DespawnAsync(string id, CancellationToken ct = default) =>
        _engine.CallAsync(o => _engine.EntitiesRpc.DespawnAsync(new Proto.EntityRequest { Id = id }, o), $"remover a entidade \"{id}\"", ct);

    /// <summary>Inspeciona o corpo simulado (ossos, músculos, ativações, tensões, centro de massa, dor).</summary>
    /// <exception cref="EngineException">Entidade sem corpo (<see cref="EngineErrorKind.FailedPrecondition"/>) ou inexistente.</exception>
    public BodyInfo InspectBody(string id) =>
        BodyInfo.FromProto(_engine.Call(o => _engine.EntitiesRpc.InspectBody(new Proto.EntityRequest { Id = id }, o), $"inspecionar o corpo de \"{id}\""));

    /// <summary>Versão assíncrona de <see cref="InspectBody"/>.</summary>
    public async Task<BodyInfo> InspectBodyAsync(string id, CancellationToken ct = default) =>
        BodyInfo.FromProto(await _engine.CallAsync(o => _engine.EntitiesRpc.InspectBodyAsync(new Proto.EntityRequest { Id = id }, o), $"inspecionar o corpo de \"{id}\"", ct).ConfigureAwait(false));

    /// <summary>Ação nomeada de botão (valor 1), por exemplo <c>Action("npc1", "pular")</c>.</summary>
    public void Action(string entity, string action) => Action(entity, action, 1f);

    /// <summary>Ação nomeada com valor (botão 0/1 ou eixo -1..1).</summary>
    public void Action(string entity, string action, float value) =>
        SendAction(ActionRequest(entity, action, value, 0f, 0f, null));

    /// <summary>Ação nomeada com eixo 2D, por exemplo <c>Action("npc1", "andar", 0, 1)</c> para frente.</summary>
    public void Action(string entity, string action, float x, float y) =>
        SendAction(ActionRequest(entity, action, 1f, x, y, null));

    /// <summary>Ação nomeada com parâmetros extras (por exemplo o alvo de <c>andar_ate</c>).</summary>
    public void Action(string entity, string action, IReadOnlyDictionary<string, object?> parameters, float value = 1f, float x = 0f, float y = 0f) =>
        SendAction(ActionRequest(entity, action, value, x, y, parameters));

    /// <summary>Versão assíncrona de <see cref="Action(string, string)"/>.</summary>
    public Task ActionAsync(string entity, string action, CancellationToken ct = default) =>
        SendActionAsync(ActionRequest(entity, action, 1f, 0f, 0f, null), ct);

    /// <summary>Versão assíncrona de <see cref="Action(string, string, float, float)"/>.</summary>
    public Task ActionAsync(string entity, string action, float x, float y, CancellationToken ct = default) =>
        SendActionAsync(ActionRequest(entity, action, 1f, x, y, null), ct);

    /// <summary>Versão assíncrona de <see cref="Action(string, string, IReadOnlyDictionary{string, object?}, float, float, float)"/>.</summary>
    public Task ActionAsync(string entity, string action, IReadOnlyDictionary<string, object?> parameters, float value = 1f, float x = 0f, float y = 0f, CancellationToken ct = default) =>
        SendActionAsync(ActionRequest(entity, action, value, x, y, parameters), ct);

    /// <summary>
    /// Toca uma animação no corpo da entidade: a ação nomeada <c>animar</c> com os parâmetros <c>clip</c>,
    /// <c>speed</c> e <c>loop</c>. A animação vira alvo dos músculos, então o corpo simulado tenta segui-la.
    /// </summary>
    /// <param name="entity">Entidade com corpo.</param>
    /// <param name="clip">Nome do clipe (por exemplo <c>acenar</c>).</param>
    /// <param name="speed">Velocidade de reprodução (1 = normal).</param>
    /// <param name="loop">Repete até outra animação.</param>
    public void Animate(string entity, string clip, float speed = 1f, bool loop = false) =>
        SendAction(ActionRequest(entity, AnimateAction, 1f, 0f, 0f, AnimationParams(clip, speed, loop)));

    /// <summary>Versão assíncrona de <see cref="Animate"/>.</summary>
    public Task AnimateAsync(string entity, string clip, float speed = 1f, bool loop = false, CancellationToken ct = default) =>
        SendActionAsync(ActionRequest(entity, AnimateAction, 1f, 0f, 0f, AnimationParams(clip, speed, loop)), ct);

    /// <summary>Define a ativação (0..1) de todos os músculos, na ordem de <see cref="BodyInfo.Muscles"/>.</summary>
    public void SetMuscles(string entity, IReadOnlyList<float> activations) =>
        _engine.Call(o => _engine.EntitiesRpc.SetMuscles(MuscleRequest(entity, activations), o), $"ativar os músculos de \"{entity}\"");

    /// <summary>
    /// Define a ativação (0..1) de alguns músculos pelo nome; os outros ficam como estão. Faz uma leitura do corpo antes.
    /// </summary>
    /// <exception cref="ArgumentException">Músculo inexistente.</exception>
    public void SetMuscles(string entity, IReadOnlyDictionary<string, float> byName) =>
        SetMuscles(entity, MergeActivations(InspectBody(entity), byName));

    /// <summary>Versão assíncrona de <see cref="SetMuscles(string, IReadOnlyList{float})"/>.</summary>
    public Task SetMusclesAsync(string entity, IReadOnlyList<float> activations, CancellationToken ct = default) =>
        _engine.CallAsync(o => _engine.EntitiesRpc.SetMusclesAsync(MuscleRequest(entity, activations), o), $"ativar os músculos de \"{entity}\"", ct);

    /// <summary>Versão assíncrona de <see cref="SetMuscles(string, IReadOnlyDictionary{string, float})"/>.</summary>
    public async Task SetMusclesAsync(string entity, IReadOnlyDictionary<string, float> byName, CancellationToken ct = default) =>
        await SetMusclesAsync(entity, MergeActivations(await InspectBodyAsync(entity, ct).ConfigureAwait(false), byName), ct).ConfigureAwait(false);

    private void SendAction(Proto.ActionRequest request) =>
        _engine.Call(o => _engine.EntitiesRpc.SendAction(request, o), $"ação \"{request.Action}\" em \"{request.Entity}\"");

    private Task SendActionAsync(Proto.ActionRequest request, CancellationToken ct) =>
        _engine.CallAsync(o => _engine.EntitiesRpc.SendActionAsync(request, o), $"ação \"{request.Action}\" em \"{request.Entity}\"", ct);

    private static Proto.ActionRequest ActionRequest(string entity, string action, float value, float x, float y, IReadOnlyDictionary<string, object?>? parameters)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(entity);
        ArgumentException.ThrowIfNullOrWhiteSpace(action);
        var request = new Proto.ActionRequest { Entity = entity, Action = action, Value = value, X = x, Y = y };
        ProtoMap.Fill(request.Params, parameters);
        return request;
    }

    private static Dictionary<string, object?> AnimationParams(string clip, float speed, bool loop)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(clip);
        return new Dictionary<string, object?>(StringComparer.Ordinal) { ["clip"] = clip, ["speed"] = speed, ["loop"] = loop };
    }

    private static Proto.MuscleRequest MuscleRequest(string entity, IReadOnlyList<float> activations)
    {
        ArgumentNullException.ThrowIfNull(activations);
        var request = new Proto.MuscleRequest { Entity = entity };
        request.Activations.AddRange(activations.Select(a => Math.Clamp(a, 0f, 1f)));
        return request;
    }

    private static float[] MergeActivations(BodyInfo body, IReadOnlyDictionary<string, float> byName)
    {
        var result = new float[body.Muscles.Count];
        for (var i = 0; i < result.Length; i++)
        {
            result[i] = i < body.Activations.Count ? body.Activations[i] : 0f;
        }

        foreach (var (name, activation) in byName)
        {
            var index = -1;
            for (var i = 0; i < body.Muscles.Count; i++)
            {
                if (string.Equals(body.Muscles[i], name, StringComparison.Ordinal))
                {
                    index = i;
                    break;
                }
            }

            if (index < 0)
            {
                throw new ArgumentException($"o corpo de \"{body.Entity}\" não tem o músculo \"{name}\"", nameof(byName));
            }

            result[index] = activation;
        }

        return result;
    }

    private static Proto.ListEntitiesRequest ListRequest(string kind, string tag) =>
        new() { Kind = kind ?? string.Empty, Tag = tag ?? string.Empty };

    private static Proto.MoveEntityRequest MoveRequest(string id, Transform transform) =>
        new() { Id = id, Transform = ProtoMap.ToProto(transform) };

    private static IReadOnlyList<Entity> ToList(Proto.EntityList list) => list.Entities.Select(Entity.FromProto).ToList().AsReadOnly();
}
