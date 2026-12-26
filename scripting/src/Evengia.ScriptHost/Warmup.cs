using System.Diagnostics;
using System.Globalization;
using System.Text.Json;
using Evengia.Sdk;

namespace Evengia.ScriptHost;

/// <summary>
/// Passa uma vez, na carga e fora do passo, pelo que os scripts mais usam: leituras da engine, números e textos, JSON e
/// arquivo. O .NET compila e carrega cada caminho na estreia; aqui isso acontece com a tela de carregamento.
/// </summary>
internal static class Warmup
{
    private sealed record Sample(string Name, int[] Values, Dictionary<string, double> Map);

    /// <summary>Só lê: nada muda no jogo.</summary>
    public static void Run(EngineClient engine, HostLog log)
    {
        var started = Stopwatch.GetTimestamp();
        var ctx = engine.CreateContext("aquecimento", NoSink.Instance);
        var entity = string.Empty;
        Action[] steps =
        [
            () => entity = ctx.Entities.List().FirstOrDefault()?.Id ?? string.Empty,
            () => _ = ctx.Entities.Find(entity),
            () => _ = ctx.Entities.Find("__nada__"),
            () => _ = ctx.Vars.All(),
            () => _ = ctx.Vars.Get("__nada__", 0L) + ctx.Vars.Get("__nada__", 0.0),
            () => _ = ctx.Vars.Get("__nada__", string.Empty).Length + (ctx.Vars.Get("__nada__", false) ? 1 : 0),
            () => _ = ctx.Game.TryEvaluate("time() > 0", out _, out _),
            () => _ = ctx.Input.State(),
            () => _ = ctx.Input.ActionPressed("__nada__"),
            () => _ = ctx.Input.Action("__nada__").Value,
            () => _ = ctx.Physics.Velocity(entity),
            () => _ = ctx.Physics.Raycast(Vec3.Zero, Vec3.Forward, 1f),
            () => _ = ctx.Race.Find("__nada__"),
            () => _ = ctx.Items.Count(entity, "__nada__"),
            Texts,
            Json,
        ];
        foreach (var step in steps)
        {
            try
            {
                step();
            }
            catch (Exception ex)
            {
                // Sem janela, sem entidade ou sem corrida, a leitura falha; o caminho já ficou compilado.
                log.Debug($"aquecimento: {ex.Message}");
            }
        }

        log.Debug(string.Create(CultureInfo.InvariantCulture, $"aquecimento: {Stopwatch.GetElapsedTime(started).TotalMilliseconds:0} ms"));
    }

    private static void Texts()
    {
        _ = $"{1.5f:0.00} {2:00} {TimeSpan.FromSeconds(3):mm\\:ss}";
        _ = string.Create(CultureInfo.InvariantCulture, $"{1.5} {2}");
        _ = string.Join(", ", new[] { 3, 1, 2 }.OrderBy(x => x).Select(x => x.ToString(CultureInfo.InvariantCulture)));
        _ = MathF.Round(1.234f) + (float)double.Parse("1.5", CultureInfo.InvariantCulture);
    }

    private static void Json()
    {
        var file = Path.GetTempFileName();
        try
        {
            File.WriteAllText(file, JsonSerializer.Serialize(new Sample("a", [1], new() { ["b"] = 1.5 })));
            _ = JsonSerializer.Deserialize<Sample>(File.ReadAllText(file));
        }
        finally
        {
            File.Delete(file);
        }
    }

    private sealed class NoSink : IScriptLogSink
    {
        public static NoSink Instance { get; } = new();

        public void Write(ScriptLogLevel level, string source, string message)
        {
        }
    }
}
