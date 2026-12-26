using System.Collections.Concurrent;
using System.Diagnostics.CodeAnalysis;

namespace Evengia.Sdk;

/// <summary>
/// Leitura de arquivos sem segurar o jogo: o disco é lido noutra thread, e a resposta chega ao script no fim de um passo
/// seguinte, na mesma thread de <c>OnTick</c>. As classes de arquivo do .NET continuam valendo para quem preferir.
/// </summary>
public sealed class FilesApi
{
    private readonly ConcurrentQueue<Action> _ready = new();
    private readonly CancellationToken _stopping;

    internal FilesApi(CancellationToken stopping) => _stopping = stopping;

    /// <summary>Lê um texto. <paramref name="then"/> recebe o conteúdo, ou nulo se o arquivo não existe ou não abre.</summary>
    /// <param name="path">Caminho do arquivo.</param>
    /// <param name="then">Chamado num passo seguinte. Não é chamado se o script parar antes.</param>
    public void ReadText(string path, Action<string?> then) => Read(path, File.ReadAllText, then);

    /// <summary>Lê um texto e o converte de JSON, tudo fora do passo. <paramref name="then"/> recebe nulo se não der.</summary>
    /// <typeparam name="T">Tipo a montar.</typeparam>
    /// <param name="path">Caminho do arquivo.</param>
    /// <param name="then">Chamado num passo seguinte. Não é chamado se o script parar antes.</param>
    public void ReadJson<T>(string path, Action<T?> then)
        where T : class =>
        Read(path, p => System.Text.Json.JsonSerializer.Deserialize<T>(File.ReadAllText(p)), then);

    internal bool TryTake([NotNullWhen(true)] out Action? ready) => _ready.TryDequeue(out ready);

    private void Read<T>(string path, Func<string, T?> read, Action<T?> then)
        where T : class
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(path);
        ArgumentNullException.ThrowIfNull(then);
        _ = Task.Run(
            () =>
            {
                T? value = null;
                try
                {
                    value = read(path);
                }
                catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or System.Text.Json.JsonException or NotSupportedException)
                {
                    // Sem arquivo ou sem formato: o script recebe nulo e decide.
                }

                _ready.Enqueue(() => then(value));
            },
            _stopping);
    }
}
