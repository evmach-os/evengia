using Proto = Evengia.Protocol.V1;

namespace Evengia.Sdk;

/// <summary>Informações do núcleo.</summary>
/// <param name="EngineVersion">Versão da engine.</param>
/// <param name="ApiVersion">Versão do contrato gRPC.</param>
/// <param name="ProjectName">Nome do projeto aberto.</param>
/// <param name="ProjectDir">Pasta do projeto.</param>
/// <param name="Scene">Cena carregada.</param>
/// <param name="Dim"><c>2d</c> ou <c>3d</c>.</param>
/// <param name="Mode"><c>editor</c>, <c>runtime</c> ou <c>headless</c>.</param>
/// <param name="Capabilities">Capacidades extras anunciadas.</param>
public sealed record EngineInfo(
    string EngineVersion,
    uint ApiVersion,
    string ProjectName,
    string ProjectDir,
    string Scene,
    string Dim,
    string Mode,
    IReadOnlyList<string> Capabilities)
{
    /// <summary>A cena é 2D?</summary>
    public bool Is2D => string.Equals(Dim, "2d", StringComparison.OrdinalIgnoreCase);

    internal static EngineInfo FromProto(Proto.EngineInfo i) => new(
        i.EngineVersion, i.ApiVersion, i.ProjectName, i.ProjectDir, i.Scene, i.Dim, i.Mode, i.Capabilities.ToList().AsReadOnly());
}

/// <summary>Informações do núcleo e o log dele.</summary>
public sealed class EngineApi
{
    private readonly EngineClient _engine;

    internal EngineApi(EngineClient engine) => _engine = engine;

    /// <summary>Versão, projeto, cena, dimensão e modo do núcleo.</summary>
    public EngineInfo Info() => _engine.GetInfo();

    /// <summary>Versão assíncrona de <see cref="Info"/>.</summary>
    public Task<EngineInfo> InfoAsync(CancellationToken ct = default) => _engine.GetInfoAsync(ct);

    /// <summary>Últimas linhas do log do núcleo.</summary>
    /// <param name="maxLines">Máximo de linhas (0 = o padrão do núcleo).</param>
    /// <param name="minLevel">Nível mínimo: trace, debug, info, warn ou error.</param>
    public IReadOnlyList<string> Logs(uint maxLines = 100, string minLevel = "info") =>
        _engine.Call(o => _engine.EngineRpc.GetLogs(Request(maxLines, minLevel), o), "ler o log do núcleo").Lines.ToList().AsReadOnly();

    /// <summary>Versão assíncrona de <see cref="Logs"/>.</summary>
    public async Task<IReadOnlyList<string>> LogsAsync(uint maxLines = 100, string minLevel = "info", CancellationToken ct = default) =>
        (await _engine.CallAsync(o => _engine.EngineRpc.GetLogsAsync(Request(maxLines, minLevel), o), "ler o log do núcleo", ct).ConfigureAwait(false))
            .Lines.ToList().AsReadOnly();

    private static Proto.GetLogsRequest Request(uint maxLines, string minLevel) =>
        new() { MaxLines = maxLines, MinLevel = minLevel ?? string.Empty };
}
