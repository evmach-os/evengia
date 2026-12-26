using System.Text.Json.Nodes;
using Proto = Evengia.Protocol.V1;

namespace Evengia.Sdk;

/// <summary>
/// Modo de câmera, no JSON de <c>world::CameraMode</c> (enum externo do serde; <c>Vec3</c> = <c>[x, y, z]</c>;
/// ângulos em graus nas câmeras).
/// </summary>
public sealed class CameraMode
{
    private readonly JsonNode _json;

    private CameraMode(JsonNode json)
    {
        _json = json;
        Kind = JsonValues.VariantOf(json);
    }

    /// <summary>Variante: Head, ThirdPerson, FixedLookAt, Fixed, Orbit, Rail, Free, Side2D ou Top2D.</summary>
    public string Kind { get; }

    /// <summary>Presa à cabeça do corpo, na posição dos olhos (o corpo simulado move a visão).</summary>
    public static CameraMode Head(string entity) =>
        Variant("Head", new JsonObject { ["entity"] = entity });

    /// <summary>Terceira pessoa: segue o alvo com braço de mola e colisão com o cenário.</summary>
    /// <param name="target">Entidade seguida.</param>
    /// <param name="distance">Distância desejada, m.</param>
    /// <param name="height">Altura sobre o alvo, m.</param>
    /// <param name="minDistance">Distância mínima (colisão), m.</param>
    /// <param name="spring">Rigidez da mola, 1/s.</param>
    /// <param name="yaw">Guinada orbital, graus.</param>
    /// <param name="pitch">Arfagem, graus.</param>
    public static CameraMode ThirdPerson(
        string target,
        float distance = 4f,
        float height = 1.6f,
        float minDistance = 0.5f,
        float spring = 8f,
        float yaw = 0f,
        float pitch = -10f) =>
        Variant("ThirdPerson", new JsonObject
        {
            ["target"] = target,
            ["distance"] = distance,
            ["height"] = height,
            ["min_distance"] = minDistance,
            ["spring"] = spring,
            ["yaw"] = yaw,
            ["pitch"] = pitch,
        });

    /// <summary>Parada em <paramref name="position"/>, girando para acompanhar <paramref name="target"/>.</summary>
    public static CameraMode FixedLookAt(Vec3 position, string target) =>
        Variant("FixedLookAt", new JsonObject { ["position"] = JsonValues.Vec(position), ["target"] = target });

    /// <summary>Posição e direção travadas.</summary>
    public static CameraMode Fixed(Vec3 position, Quat rotation) =>
        Variant("Fixed", new JsonObject { ["position"] = JsonValues.Vec(position), ["rotation"] = JsonValues.ToNode(rotation) });

    /// <summary>Gira em torno de um ponto.</summary>
    /// <param name="center">Centro.</param>
    /// <param name="radius">Raio, m.</param>
    /// <param name="height">Altura sobre o centro, m.</param>
    /// <param name="speedDegS">Velocidade angular, graus/s.</param>
    public static CameraMode Orbit(Vec3 center, float radius, float height = 2f, float speedDegS = 10f) =>
        Variant("Orbit", OrbitNode(new JsonObject { ["Point"] = JsonValues.Vec(center) }, radius, height, speedDegS));

    /// <summary>Gira em torno de uma entidade.</summary>
    /// <param name="entity">Entidade no centro.</param>
    /// <param name="radius">Raio, m.</param>
    /// <param name="height">Altura sobre o centro, m.</param>
    /// <param name="speedDegS">Velocidade angular, graus/s.</param>
    public static CameraMode Orbit(string entity, float radius, float height = 2f, float speedDegS = 10f) =>
        Variant("Orbit", OrbitNode(new JsonObject { ["Entity"] = entity }, radius, height, speedDegS));

    /// <summary>Percorre uma curva (Catmull-Rom) olhando para a frente, ou para uma entidade.</summary>
    /// <param name="points">Pontos de controle.</param>
    /// <param name="durationS">Duração do percurso, s.</param>
    /// <param name="looped">Repete.</param>
    /// <param name="lookAtEntity">Entidade para onde olhar (nulo = na direção do trilho).</param>
    public static CameraMode Rail(IReadOnlyList<Vec3> points, float durationS, bool looped = false, string? lookAtEntity = null) =>
        RailCore(points, durationS, looped, lookAtEntity is null ? JsonValue.Create("Forward") : new JsonObject { ["Entity"] = lookAtEntity });

    /// <summary>Percorre uma curva (Catmull-Rom) olhando para um ponto.</summary>
    public static CameraMode Rail(IReadOnlyList<Vec3> points, float durationS, bool looped, Vec3 lookAtPoint) =>
        RailCore(points, durationS, looped, new JsonObject { ["Point"] = JsonValues.Vec(lookAtPoint) });

    /// <summary>Voo livre (editor, espectador).</summary>
    /// <param name="position">Posição.</param>
    /// <param name="yaw">Guinada, graus.</param>
    /// <param name="pitch">Arfagem, graus.</param>
    public static CameraMode Free(Vec3 position, float yaw = 0f, float pitch = -15f) =>
        Variant("Free", new JsonObject { ["position"] = JsonValues.Vec(position), ["yaw"] = yaw, ["pitch"] = pitch });

    /// <summary>2D lateral (ortográfica no plano XY), seguindo um alvo dentro de limites.</summary>
    /// <param name="target">Alvo.</param>
    /// <param name="halfHeight">Meia altura visível, m.</param>
    /// <param name="bounds">Limites do centro da câmera (nulo = sem limites).</param>
    public static CameraMode Side2D(string target, float halfHeight = 6f, CameraBounds? bounds = null) =>
        Variant("Side2D", Camera2D(target, halfHeight, bounds));

    /// <summary>2D de cima (ortográfica olhando para baixo, plano XZ).</summary>
    /// <param name="target">Alvo.</param>
    /// <param name="halfHeight">Meia altura visível, m.</param>
    /// <param name="bounds">Limites do centro da câmera (nulo = sem limites).</param>
    public static CameraMode Top2D(string target, float halfHeight = 10f, CameraBounds? bounds = null) =>
        Variant("Top2D", Camera2D(target, halfHeight, bounds));

    /// <summary>Modo a partir do JSON de <c>world::CameraMode</c> (para variantes novas).</summary>
    /// <exception cref="ArgumentException">JSON inválido ou que não é variante.</exception>
    public static CameraMode Raw(string json) =>
        new(JsonValues.Parse(json) ?? throw new ArgumentException("JSON de câmera vazio", nameof(json)));

    /// <summary>JSON compacto do modo.</summary>
    public string ToJson() => _json.ToJsonString(JsonValues.Compact);

    /// <summary>O JSON.</summary>
    public override string ToString() => ToJson();

    private static CameraMode Variant(string name, JsonNode payload) => new(JsonValues.Tagged(name, payload));

    private static JsonObject OrbitNode(JsonNode center, float radius, float height, float speedDegS) => new()
    {
        ["center"] = center,
        ["radius"] = radius,
        ["height"] = height,
        ["speed_deg_s"] = speedDegS,
    };

    private static CameraMode RailCore(IReadOnlyList<Vec3> points, float durationS, bool looped, JsonNode look)
    {
        ArgumentNullException.ThrowIfNull(points);
        if (points.Count < 2)
        {
            throw new ArgumentException("o trilho precisa de pelo menos 2 pontos", nameof(points));
        }

        var array = new JsonArray();
        foreach (var p in points)
        {
            array.Add(JsonValues.Vec(p));
        }

        return Variant("Rail", new JsonObject
        {
            ["points"] = array,
            ["look"] = look,
            ["duration_s"] = durationS,
            ["looped"] = looped,
        });
    }

    private static JsonObject Camera2D(string target, float halfHeight, CameraBounds? bounds) => new()
    {
        ["target"] = target,
        ["half_height"] = halfHeight,
        ["bounds"] = bounds is { } b ? JsonValues.ToNode(b) : null,
    };
}

/// <summary>Câmera da cena.</summary>
/// <param name="Id">Id único.</param>
/// <param name="Name">Nome para exibir.</param>
/// <param name="ModeJson">JSON de <c>world::CameraMode</c>.</param>
/// <param name="FovDeg">Campo de visão vertical, graus.</param>
/// <param name="Active">É a câmera ativa.</param>
public sealed record CameraInfo(string Id, string Name, string ModeJson, float FovDeg, bool Active)
{
    /// <summary>Variante do modo (Free, ThirdPerson, ...), ou vazio se o JSON não for reconhecido.</summary>
    public string ModeKind
    {
        get
        {
            try
            {
                return JsonValues.VariantOf(JsonNode.Parse(ModeJson));
            }
            catch (Exception ex) when (ex is ArgumentException or System.Text.Json.JsonException)
            {
                return string.Empty;
            }
        }
    }

    internal static CameraInfo FromProto(Proto.Camera c) => new(c.Id, c.Name, c.ModeJson, c.FovDeg, c.Active);

    internal Proto.Camera ToProto() => new() { Id = Id, Name = Name, ModeJson = ModeJson, FovDeg = FovDeg, Active = Active };
}

/// <summary>Câmeras: listar, ativar (corte seco ou transição suave), criar ou alterar.</summary>
public sealed class CamerasApi
{
    private readonly EngineClient _engine;

    internal CamerasApi(EngineClient engine) => _engine = engine;

    /// <summary>Todas as câmeras da cena.</summary>
    public IReadOnlyList<CameraInfo> List() =>
        ToList(_engine.Call(o => _engine.CamerasRpc.List(new Proto.Empty(), o), "listar câmeras"));

    /// <summary>Versão assíncrona de <see cref="List"/>.</summary>
    public async Task<IReadOnlyList<CameraInfo>> ListAsync(CancellationToken ct = default) =>
        ToList(await _engine.CallAsync(o => _engine.CamerasRpc.ListAsync(new Proto.Empty(), o), "listar câmeras", ct).ConfigureAwait(false));

    /// <summary>A câmera ativa, ou nulo.</summary>
    public CameraInfo? Active() => List().FirstOrDefault(c => c.Active);

    /// <summary>Ativa uma câmera.</summary>
    /// <param name="id">Id da câmera.</param>
    /// <param name="transitionS">0 = corte seco; maior que 0 = transição suave com essa duração, s.</param>
    public CameraInfo Activate(string id, float transitionS = 0f) =>
        CameraInfo.FromProto(_engine.Call(o => _engine.CamerasRpc.SetActive(ActiveRequest(id, transitionS), o), $"ativar a câmera \"{id}\""));

    /// <summary>Versão assíncrona de <see cref="Activate"/>.</summary>
    public async Task<CameraInfo> ActivateAsync(string id, float transitionS = 0f, CancellationToken ct = default) =>
        CameraInfo.FromProto(await _engine.CallAsync(o => _engine.CamerasRpc.SetActiveAsync(ActiveRequest(id, transitionS), o), $"ativar a câmera \"{id}\"", ct).ConfigureAwait(false));

    /// <summary>Cria uma câmera ou substitui a de mesmo id.</summary>
    /// <param name="id">Id.</param>
    /// <param name="mode">Modo (<see cref="CameraMode.ThirdPerson"/>, <see cref="CameraMode.Orbit(string, float, float, float)"/>...).</param>
    /// <param name="name">Nome para exibir (nulo = o id).</param>
    /// <param name="fovDeg">Campo de visão vertical, graus.</param>
    public CameraInfo Create(string id, CameraMode mode, string? name = null, float fovDeg = 60f) =>
        Upsert(Describe(id, mode, name, fovDeg));

    /// <summary>Versão assíncrona de <see cref="Create"/>.</summary>
    public Task<CameraInfo> CreateAsync(string id, CameraMode mode, string? name = null, float fovDeg = 60f, CancellationToken ct = default) =>
        UpsertAsync(Describe(id, mode, name, fovDeg), ct);

    /// <summary>Cria ou altera uma câmera a partir da descrição completa.</summary>
    public CameraInfo Upsert(CameraInfo camera)
    {
        ArgumentNullException.ThrowIfNull(camera);
        return CameraInfo.FromProto(_engine.Call(o => _engine.CamerasRpc.Upsert(camera.ToProto(), o), $"gravar a câmera \"{camera.Id}\""));
    }

    /// <summary>Versão assíncrona de <see cref="Upsert"/>.</summary>
    public async Task<CameraInfo> UpsertAsync(CameraInfo camera, CancellationToken ct = default)
    {
        ArgumentNullException.ThrowIfNull(camera);
        return CameraInfo.FromProto(await _engine.CallAsync(o => _engine.CamerasRpc.UpsertAsync(camera.ToProto(), o), $"gravar a câmera \"{camera.Id}\"", ct).ConfigureAwait(false));
    }

    private static CameraInfo Describe(string id, CameraMode mode, string? name, float fovDeg)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(id);
        ArgumentNullException.ThrowIfNull(mode);
        return new CameraInfo(id, name ?? id, mode.ToJson(), fovDeg, false);
    }

    private static Proto.SetActiveCameraRequest ActiveRequest(string id, float transitionS) =>
        new() { Id = id, TransitionS = Math.Max(0f, transitionS) };

    private static IReadOnlyList<CameraInfo> ToList(Proto.CameraList list) =>
        list.Cameras.Select(CameraInfo.FromProto).ToList().AsReadOnly();
}
