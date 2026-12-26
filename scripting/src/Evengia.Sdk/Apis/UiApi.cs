using Proto = Evengia.Protocol.V1;

namespace Evengia.Sdk;

/// <summary>Telas da interface de jogo (<c>ui/*.ui.ron</c>).</summary>
/// <param name="Open">Abertas agora.</param>
/// <param name="Available">Todas as do projeto.</param>
public sealed record UiScreens(IReadOnlyList<string> Open, IReadOnlyList<string> Available)
{
    /// <summary>A tela está aberta?</summary>
    public bool IsOpen(string screen) => Open.Contains(screen, StringComparer.Ordinal);

    internal static UiScreens FromProto(Proto.UiScreens s) => new(s.Open.ToList().AsReadOnly(), s.Available.ToList().AsReadOnly());
}

/// <summary>
/// Interface do jogo: mostrar e esconder telas. Textos e barras ligados a variáveis se atualizam sozinhos quando o
/// script muda a variável (<see cref="VarsApi.Set"/>).
/// </summary>
public sealed class UiApi
{
    private const string Service = "Ui";

    private readonly EngineClient _engine;

    internal UiApi(EngineClient engine) => _engine = engine;

    /// <summary>Mostra uma tela.</summary>
    /// <param name="screen">Id da tela.</param>
    /// <param name="data">Dados para a tela (bool, número, texto, Vec3 ou lista).</param>
    public void Show(string screen, IReadOnlyDictionary<string, object?>? data = null) =>
        _engine.Call(o => _engine.UiRpc.Show(Request(screen, data), o), $"mostrar a tela \"{screen}\"", Service);

    /// <summary>Versão assíncrona de <see cref="Show"/>.</summary>
    public Task ShowAsync(string screen, IReadOnlyDictionary<string, object?>? data = null, CancellationToken ct = default) =>
        _engine.CallAsync(o => _engine.UiRpc.ShowAsync(Request(screen, data), o), $"mostrar a tela \"{screen}\"", ct, Service);

    /// <summary>Esconde uma tela.</summary>
    public void Hide(string screen) =>
        _engine.Call(o => _engine.UiRpc.Hide(Request(screen, null), o), $"esconder a tela \"{screen}\"", Service);

    /// <summary>Versão assíncrona de <see cref="Hide"/>.</summary>
    public Task HideAsync(string screen, CancellationToken ct = default) =>
        _engine.CallAsync(o => _engine.UiRpc.HideAsync(Request(screen, null), o), $"esconder a tela \"{screen}\"", ct, Service);

    /// <summary>Telas abertas e disponíveis.</summary>
    public UiScreens Screens() =>
        UiScreens.FromProto(_engine.Call(o => _engine.UiRpc.GetScreens(new Proto.Empty(), o), "listar as telas", Service));

    /// <summary>Versão assíncrona de <see cref="Screens"/>.</summary>
    public async Task<UiScreens> ScreensAsync(CancellationToken ct = default) =>
        UiScreens.FromProto(await _engine.CallAsync(o => _engine.UiRpc.GetScreensAsync(new Proto.Empty(), o), "listar as telas", ct, Service).ConfigureAwait(false));

    /// <summary>A tela está aberta?</summary>
    public bool IsOpen(string screen) => Screens().IsOpen(screen);

    private static Proto.UiRequest Request(string screen, IReadOnlyDictionary<string, object?>? data)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(screen);
        var request = new Proto.UiRequest { Screen = screen };
        ProtoMap.Fill(request.Data, data);
        return request;
    }
}
