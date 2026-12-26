using System.Diagnostics.CodeAnalysis;
using System.Globalization;
using Proto = Evengia.Protocol.V1;

namespace Evengia.Sdk;

/// <summary>
/// Evento de jogo vindo do núcleo (ou disparado por um script): <c>tick</c>, <c>game.start</c>, <c>trigger.enter</c>,
/// <c>trigger.exit</c>, <c>objective.done</c>, <c>game.won</c>, <c>dialog.line</c>, <c>interaction</c>,
/// <c>physics.impact</c>, <c>entity.died</c>...
/// </summary>
public sealed class GameEvent
{
    private static readonly IReadOnlyDictionary<string, object?> s_empty =
        new Dictionary<string, object?>(StringComparer.Ordinal).AsReadOnly();

    /// <summary>Cria um evento (para disparar com <see cref="GameApi.Fire(GameEvent)"/>).</summary>
    /// <param name="type">Tipo, por exemplo <c>"porta.aberta"</c>.</param>
    /// <param name="source">Quem causou (id de entidade, ou vazio).</param>
    /// <param name="target">Quem foi afetado (id de entidade, ou vazio).</param>
    /// <param name="data">Dados extras (bool, número, texto, Vec3 ou lista).</param>
    /// <param name="step">Passo da simulação.</param>
    /// <param name="time">Tempo simulado, s.</param>
    /// <param name="dt">Só em <c>tick</c>: tempo simulado desde o tick anterior, s.</param>
    public GameEvent(
        string type,
        string source = "",
        string target = "",
        IReadOnlyDictionary<string, object?>? data = null,
        ulong step = 0,
        double time = 0,
        float dt = 0)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(type);
        Type = type;
        Source = source ?? string.Empty;
        Target = target ?? string.Empty;
        Data = data ?? s_empty;
        Step = step;
        Time = time;
        Dt = dt;
    }

    /// <summary>Tipo do evento.</summary>
    public string Type { get; }

    /// <summary>Quem causou o evento (por exemplo, a entidade que entrou no gatilho). Vazio se não se aplica.</summary>
    public string Source { get; }

    /// <summary>Quem foi afetado (por exemplo, o gatilho). Vazio se não se aplica.</summary>
    public string Target { get; }

    /// <summary>Dados extras (valores normalizados: bool, long, double, string, Vec3 ou lista).</summary>
    public IReadOnlyDictionary<string, object?> Data { get; }

    /// <summary>Passo da simulação em que o evento aconteceu.</summary>
    public ulong Step { get; }

    /// <summary>Tempo simulado em que o evento aconteceu, s.</summary>
    public double Time { get; }

    /// <summary>Só em <c>tick</c>: tempo simulado desde o tick anterior, s.</summary>
    public float Dt { get; }

    /// <summary>É um tick?</summary>
    public bool IsTick => Type == "tick";

    /// <summary>
    /// O tipo bate com <paramref name="pattern"/>? Aceita o tipo exato (<c>"trigger.enter"</c>), um prefixo terminado
    /// em ponto (<c>"trigger."</c>) ou a família sem o ponto (<c>"trigger"</c> casa <c>"trigger.enter"</c>).
    /// </summary>
    public bool Is(string pattern)
    {
        ArgumentNullException.ThrowIfNull(pattern);
        if (Type.Equals(pattern, StringComparison.Ordinal))
        {
            return true;
        }

        return pattern.EndsWith('.')
            ? Type.StartsWith(pattern, StringComparison.Ordinal)
            : Type.Length > pattern.Length && Type[pattern.Length] == '.' && Type.StartsWith(pattern, StringComparison.Ordinal);
    }

    /// <summary>A entidade <paramref name="id"/> é a origem ou o alvo do evento?</summary>
    public bool Involves(string id) =>
        Source.Equals(id, StringComparison.Ordinal) || Target.Equals(id, StringComparison.Ordinal);

    /// <summary>Lê um dado convertido para <typeparamref name="T"/>, ou <paramref name="defaultValue"/> se não existir.</summary>
    /// <exception cref="InvalidCastException">O dado existe mas não converte.</exception>
    public T Get<T>(string key, T defaultValue) =>
        Data.TryGetValue(key, out var value) && value is not null ? ValueConvert.To<T>(value) : defaultValue;

    /// <summary>Tenta ler um dado convertido para <typeparamref name="T"/> (falso se não existe ou não converte).</summary>
    public bool TryGet<T>(string key, [MaybeNullWhen(false)] out T value)
    {
        if (Data.TryGetValue(key, out var raw) && raw is not null)
        {
            try
            {
                value = ValueConvert.To<T>(raw)!;
                return true;
            }
            catch (InvalidCastException)
            {
            }
        }

        value = default;
        return false;
    }

    /// <summary>Texto para log: <c>trigger.enter jogador → gatilho_npc {raio=1.5} @passo 120 (2,00 s)</c>.</summary>
    public override string ToString()
    {
        var who = (Source.Length, Target.Length) switch
        {
            (0, 0) => string.Empty,
            (_, 0) => $" {Source}",
            (0, _) => $" → {Target}",
            _ => $" {Source} → {Target}",
        };
        var data = Data.Count == 0
            ? string.Empty
            : " {" + string.Join(", ", Data.Select(kv => $"{kv.Key}={ValueConvert.Show(kv.Value)}")) + "}";
        return string.Create(CultureInfo.InvariantCulture, $"{Type}{who}{data} @passo {Step} ({Time:0.00} s)");
    }

    internal static GameEvent FromProto(Proto.GameEvent e) => new(
        string.IsNullOrWhiteSpace(e.Type) ? "desconhecido" : e.Type,
        e.Source,
        e.Target,
        e.Data.Count == 0 ? null : ProtoMap.FromProto(e.Data).AsReadOnly(),
        e.Step,
        e.TimeS,
        e.Dt);

    internal Proto.FireEventRequest ToFireRequest()
    {
        var request = new Proto.FireEventRequest { Type = Type, Source = Source, Target = Target };
        ProtoMap.Fill(request.Data, Data);
        return request;
    }
}
