using Proto = Evengia.Protocol.V1;

namespace Evengia.Sdk;

/// <summary>Captura de tela em PNG.</summary>
/// <param name="Width">Largura, px.</param>
/// <param name="Height">Altura, px.</param>
/// <param name="Png">Bytes do PNG.</param>
public sealed record Screenshot(uint Width, uint Height, byte[] Png)
{
    /// <summary>Grava o PNG no caminho dado (cria a pasta se preciso).</summary>
    public void Save(string path)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(path);
        var dir = Path.GetDirectoryName(Path.GetFullPath(path));
        if (!string.IsNullOrEmpty(dir))
        {
            Directory.CreateDirectory(dir);
        }

        File.WriteAllBytes(path, Png);
    }
}

/// <summary>Capturas de tela (câmera ativa, outra câmera, viewport do editor ou cabeça de um personagem).</summary>
public sealed class MediaApi
{
    private readonly EngineClient _engine;

    internal MediaApi(EngineClient engine) => _engine = engine;

    /// <summary>
    /// Captura uma imagem. Renderizar pode passar do prazo síncrono: dentro do <c>OnTick</c>, prefira
    /// <see cref="ScreenshotAsync"/>.
    /// </summary>
    /// <param name="camera">Câmera: vazio = ativa; <c>editor</c> = viewport do editor; <c>head:&lt;entidade&gt;</c> = cabeça.</param>
    /// <param name="width">Largura, px (0 = a da janela).</param>
    /// <param name="height">Altura, px (0 = a da janela).</param>
    /// <param name="debugView">Visualização de depuração: vazio, temperature, moisture, tension, wind ou lod.</param>
    public Screenshot Screenshot(string camera = "", uint width = 0, uint height = 0, string debugView = "") =>
        ToShot(_engine.Call(o => _engine.MediaRpc.Screenshot(Request(camera, width, height, debugView), o), "capturar a tela"));

    /// <summary>Versão assíncrona de <see cref="Screenshot"/>.</summary>
    public async Task<Screenshot> ScreenshotAsync(string camera = "", uint width = 0, uint height = 0, string debugView = "", CancellationToken ct = default) =>
        ToShot(await _engine.CallAsync(o => _engine.MediaRpc.ScreenshotAsync(Request(camera, width, height, debugView), o), "capturar a tela", ct).ConfigureAwait(false));

    private static Proto.ScreenshotRequest Request(string camera, uint width, uint height, string debugView) =>
        new() { Camera = camera ?? string.Empty, Width = width, Height = height, DebugView = debugView ?? string.Empty };

    private static Screenshot ToShot(Proto.Image image) => new(image.Width, image.Height, image.Png.ToByteArray());
}
