using System.Diagnostics.CodeAnalysis;
using System.Globalization;
using System.Text.Json;
using System.Threading.Channels;
using Grpc.Core;
using Grpc.Core.Interceptors;
using Grpc.Net.Client;
using Proto = Evengia.Protocol.V1;

namespace Evengia.Sdk;

/// <summary>Endereço da API gRPC local do núcleo (docs/CONTRACTS.md §8).</summary>
public static class EngineAddress
{
    /// <summary>Endereço padrão: <c>tcp://127.0.0.1:47960</c>.</summary>
    public const string Default = "tcp://127.0.0.1:47960";

    /// <summary>Variável de ambiente que sobrescreve o padrão: <c>EVENGIA_API</c>.</summary>
    public const string EnvironmentVariable = "EVENGIA_API";

    /// <summary>Porta padrão da API gRPC local.</summary>
    public const int DefaultPort = 47960;

    /// <summary>O endereço dado, senão o de <c>EVENGIA_API</c>, senão o padrão.</summary>
    public static string Resolve(string? address)
    {
        if (!string.IsNullOrWhiteSpace(address))
        {
            return address.Trim();
        }

        var env = Environment.GetEnvironmentVariable(EnvironmentVariable);
        return string.IsNullOrWhiteSpace(env) ? Default : env.Trim();
    }

    /// <summary>
    /// Converte <c>tcp://host:porta</c> (ou <c>http://host:porta</c>, ou só <c>host:porta</c>) na URI HTTP/2 sem TLS
    /// usada pelo gRPC.
    /// </summary>
    /// <exception cref="FormatException">Endereço mal formado.</exception>
    public static Uri ToUri(string address)
    {
        ArgumentNullException.ThrowIfNull(address);
        var text = address.Trim();
        if (text.StartsWith("tcp://", StringComparison.OrdinalIgnoreCase))
        {
            text = "http://" + text["tcp://".Length..];
        }
        else if (!text.Contains("://", StringComparison.Ordinal))
        {
            text = "http://" + text;
        }

        if (!Uri.TryCreate(text, UriKind.Absolute, out var uri)
            || (uri.Scheme != Uri.UriSchemeHttp && uri.Scheme != Uri.UriSchemeHttps)
            || string.IsNullOrEmpty(uri.Host))
        {
            throw new FormatException($"endereço do núcleo inválido: \"{address}\" (esperado tcp://127.0.0.1:47960)");
        }

        // Sem porta explícita, usa a padrão do contrato (47960) em vez da 80 do HTTP.
        var authority = text[(text.IndexOf("://", StringComparison.Ordinal) + 3)..].Split('/')[0];
        var port = authority.LastIndexOf(':') > authority.LastIndexOf(']') ? uri.Port : DefaultPort;
        return new Uri(string.Create(CultureInfo.InvariantCulture, $"{uri.Scheme}://{uri.Host}:{port}"));
    }
}

/// <summary>
/// Chave da API gRPC local: cada núcleo sorteia uma e a exige em toda chamada, no metadado <c>evengia-chave</c>. O host
/// de scripts a recebe do núcleo; ferramentas do usuário a acham no projeto aberto.
/// </summary>
public static class EngineKey
{
    /// <summary>Metadado gRPC que leva a chave.</summary>
    public const string MetadataName = "evengia-chave";

    /// <summary>Variável de ambiente com a chave: <c>EVENGIA_API_CHAVE</c>.</summary>
    public const string EnvironmentVariable = "EVENGIA_API_CHAVE";

    /// <summary>
    /// A chave de <c>EVENGIA_API_CHAVE</c>; senão a que o núcleo aberto em <paramref name="address"/> gravou em
    /// <c>.evengia/api*.json</c>, procurando de <paramref name="directory"/> para cima. Nulo se não achar.
    /// </summary>
    /// <param name="address">Endereço do núcleo; nulo = <c>EVENGIA_API</c> ou o padrão.</param>
    /// <param name="directory">Pasta do projeto ou dentro dele; nulo = a pasta atual.</param>
    public static string? Find(string? address = null, string? directory = null)
    {
        var env = Environment.GetEnvironmentVariable(EnvironmentVariable);
        if (!string.IsNullOrWhiteSpace(env))
        {
            return env.Trim();
        }

        var uri = EngineAddress.ToUri(EngineAddress.Resolve(address));
        for (var dir = new DirectoryInfo(directory ?? Environment.CurrentDirectory); dir is not null; dir = dir.Parent)
        {
            var state = Path.Combine(dir.FullName, ".evengia");
            if (!Directory.Exists(state))
            {
                continue;
            }

            foreach (var file in Directory.EnumerateFiles(state, "api*.json"))
            {
                if (Read(file, uri) is { } key)
                {
                    return key;
                }
            }
        }

        return null;
    }

    private static string? Read(string file, Uri uri)
    {
        try
        {
            using var json = JsonDocument.Parse(File.ReadAllBytes(file));
            var root = json.RootElement;
            return root.TryGetProperty("endereco", out var address)
                && address.GetString() is { } text
                && EngineAddress.ToUri(text) == uri
                && root.TryGetProperty("chave", out var key)
                ? key.GetString()
                : null;
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or JsonException or FormatException or InvalidOperationException)
        {
            // Arquivo de um núcleo que está fechando, ou de outra coisa: não serve.
            return null;
        }
    }
}

/// <summary>Opções do <see cref="EngineClient"/>.</summary>
public sealed class EngineClientOptions
{
    /// <summary>Prazo das chamadas síncronas (as de dentro do <c>OnTick</c>). Padrão 1 s.</summary>
    public TimeSpan SyncTimeout { get; set; } = TimeSpan.FromSeconds(1);

    /// <summary>Prazo das chamadas assíncronas. Padrão 30 s.</summary>
    public TimeSpan AsyncTimeout { get; set; } = TimeSpan.FromSeconds(30);

    /// <summary>
    /// Chave da API. Nulo = a que <see cref="EngineKey.Find"/> achar a partir da pasta atual.
    /// </summary>
    public string? Key { get; set; }

    /// <summary>Prazo para abrir a conexão TCP. Padrão 2 s.</summary>
    public TimeSpan ConnectTimeout { get; set; } = TimeSpan.FromSeconds(2);
}

/// <summary>
/// Conexão com a API gRPC local do núcleo. Um único canal HTTP/2 serve todas as APIs; ele se reconecta sozinho se o
/// núcleo reiniciar (as chamadas feitas enquanto ele está fora lançam <see cref="EngineException"/> com
/// <see cref="EngineErrorKind.Unavailable"/>). Fora do host de scripts, crie um e use
/// <see cref="CreateContext(string, IScriptLogSink?)"/> para ter as mesmas APIs de um script.
/// </summary>
public sealed class EngineClient : IDisposable
{
    private const int MaxMessageBytes = 64 << 20;

    /// <summary>Canal gRPC; nulo dentro do processo.</summary>
    private readonly GrpcChannel? _channel;
    private readonly Channel<Proto.LogRequest>? _logs;
    private readonly CancellationTokenSource _disposing = new();
    private readonly Task? _logPump;
    private long _syncTimeoutTicks;
    private long _asyncTimeoutTicks;
    private int _disposed;

    /// <summary>Cria o cliente (não conecta ainda: a conexão abre na primeira chamada).</summary>
    /// <param name="address">Endereço (<c>tcp://127.0.0.1:47960</c>); nulo = <c>EVENGIA_API</c> ou o padrão.</param>
    /// <param name="options">Opções; nulo = padrão.</param>
    public EngineClient(string? address = null, EngineClientOptions? options = null)
    {
        options ??= new EngineClientOptions();
        Address = EngineAddress.Resolve(address);
        Uri = EngineAddress.ToUri(Address);
        SyncTimeout = options.SyncTimeout;
        AsyncTimeout = options.AsyncTimeout;
        _channel = GrpcChannel.ForAddress(Uri, new GrpcChannelOptions
        {
            MaxReceiveMessageSize = MaxMessageBytes,
            MaxSendMessageSize = MaxMessageBytes,
            HttpHandler = new SocketsHttpHandler
            {
                ConnectTimeout = options.ConnectTimeout,
                EnableMultipleHttp2Connections = true,
                PooledConnectionIdleTimeout = Timeout.InfiniteTimeSpan,
                KeepAlivePingDelay = TimeSpan.FromSeconds(20),
                KeepAlivePingTimeout = TimeSpan.FromSeconds(10),
                KeepAlivePingPolicy = HttpKeepAlivePingPolicy.WithActiveRequests,
            },
            DisposeHttpClient = true,
        });

        var key = options.Key ?? EngineKey.Find(Address);
        var invoker = key is null
            ? _channel.CreateCallInvoker()
            : _channel.Intercept(metadata =>
            {
                metadata.Add(EngineKey.MetadataName, key);
                return metadata;
            });
        Connect(invoker);
        _logs = Channel.CreateBounded<Proto.LogRequest>(new BoundedChannelOptions(1024)
        {
            FullMode = BoundedChannelFullMode.DropOldest,
            SingleReader = true,
        });
        _logPump = Task.Run(PumpLogsAsync);
    }

    /// <summary>Cliente dentro do processo do jogo: chama a engine direto, sem rede.</summary>
    internal EngineClient(InProcessInvoker invoker)
    {
        var options = new EngineClientOptions();
        Address = "evengia://processo";
        Uri = new Uri(Address);
        SyncTimeout = options.SyncTimeout;
        AsyncTimeout = options.AsyncTimeout;
        Connect(invoker);
    }

    [MemberNotNull(
        nameof(EngineRpc), nameof(SimulationRpc), nameof(EntitiesRpc), nameof(SceneRpc), nameof(CamerasRpc), nameof(GameRpc),
        nameof(SnapshotsRpc), nameof(MediaRpc), nameof(EventsRpc), nameof(ScriptsRpc), nameof(InputRpc), nameof(AudioRpc),
        nameof(UiRpc), nameof(PhysicsRpc), nameof(AnimationRpc), nameof(GameplayRpc))]
    private void Connect(CallInvoker invoker)
    {
        EngineRpc = new Proto.Engine.EngineClient(invoker);
        SimulationRpc = new Proto.Simulation.SimulationClient(invoker);
        EntitiesRpc = new Proto.Entities.EntitiesClient(invoker);
        SceneRpc = new Proto.Scene.SceneClient(invoker);
        CamerasRpc = new Proto.Cameras.CamerasClient(invoker);
        GameRpc = new Proto.Game.GameClient(invoker);
        SnapshotsRpc = new Proto.Snapshots.SnapshotsClient(invoker);
        MediaRpc = new Proto.Media.MediaClient(invoker);
        EventsRpc = new Proto.Events.EventsClient(invoker);
        ScriptsRpc = new Proto.Scripts.ScriptsClient(invoker);
        InputRpc = new Proto.Input.InputClient(invoker);
        AudioRpc = new Proto.Audio.AudioClient(invoker);
        UiRpc = new Proto.Ui.UiClient(invoker);
        PhysicsRpc = new Proto.Physics.PhysicsClient(invoker);
        AnimationRpc = new Proto.Animation.AnimationClient(invoker);
        GameplayRpc = new Proto.Gameplay.GameplayClient(invoker);
    }

    /// <summary>Endereço em texto (<c>tcp://127.0.0.1:47960</c>).</summary>
    public string Address { get; }

    /// <summary>URI HTTP/2 usada pelo canal gRPC.</summary>
    public Uri Uri { get; }

    /// <summary>Prazo das chamadas síncronas.</summary>
    public TimeSpan SyncTimeout
    {
        get => TimeSpan.FromTicks(Interlocked.Read(ref _syncTimeoutTicks));
        set => Interlocked.Exchange(ref _syncTimeoutTicks, value <= TimeSpan.Zero ? TimeSpan.FromSeconds(1).Ticks : value.Ticks);
    }

    /// <summary>Prazo das chamadas assíncronas.</summary>
    public TimeSpan AsyncTimeout
    {
        get => TimeSpan.FromTicks(Interlocked.Read(ref _asyncTimeoutTicks));
        set => Interlocked.Exchange(ref _asyncTimeoutTicks, value <= TimeSpan.Zero ? TimeSpan.FromSeconds(30).Ticks : value.Ticks);
    }

    internal Proto.Engine.EngineClient EngineRpc { get; private set; }

    internal Proto.Simulation.SimulationClient SimulationRpc { get; private set; }

    internal Proto.Entities.EntitiesClient EntitiesRpc { get; private set; }

    internal Proto.Scene.SceneClient SceneRpc { get; private set; }

    internal Proto.Cameras.CamerasClient CamerasRpc { get; private set; }

    internal Proto.Game.GameClient GameRpc { get; private set; }

    internal Proto.Snapshots.SnapshotsClient SnapshotsRpc { get; private set; }

    internal Proto.Media.MediaClient MediaRpc { get; private set; }

    internal Proto.Events.EventsClient EventsRpc { get; private set; }

    internal Proto.Scripts.ScriptsClient ScriptsRpc { get; private set; }

    internal Proto.Input.InputClient InputRpc { get; private set; }

    internal Proto.Audio.AudioClient AudioRpc { get; private set; }

    internal Proto.Ui.UiClient UiRpc { get; private set; }

    internal Proto.Physics.PhysicsClient PhysicsRpc { get; private set; }

    internal Proto.Animation.AnimationClient AnimationRpc { get; private set; }

    internal Proto.Gameplay.GameplayClient GameplayRpc { get; private set; }

    /// <summary>
    /// Cria um contexto com as mesmas APIs que um script recebe (para ferramentas e testes fora do host). O autor das
    /// operações de cena é <c>script</c>.
    /// </summary>
    /// <param name="name">Nome que aparece nos logs (<c>script:&lt;nome&gt;</c>).</param>
    /// <param name="sink">Destino local do log; nulo = console.</param>
    public ScriptContext CreateContext(string name, IScriptLogSink? sink = null) =>
        new(this, name, sink ?? ConsoleLogSink.Instance, CancellationToken.None);

    /// <summary>Informações do núcleo (versão, projeto, cena, modo). Serve também para testar a conexão.</summary>
    /// <exception cref="EngineException">Núcleo fora do ar ou erro.</exception>
    public EngineInfo GetInfo() =>
        EngineInfo.FromProto(Call(o => EngineRpc.GetInfo(new Proto.Empty(), o), "ler informações do núcleo"));

    /// <summary>Versão assíncrona de <see cref="GetInfo"/>.</summary>
    public async Task<EngineInfo> GetInfoAsync(CancellationToken ct = default) =>
        EngineInfo.FromProto(await CallAsync(o => EngineRpc.GetInfoAsync(new Proto.Empty(), o), "ler informações do núcleo", ct).ConfigureAwait(false));

    /// <summary>Chamada síncrona com prazo <see cref="SyncTimeout"/>; erros gRPC viram <see cref="EngineException"/>.</summary>
    /// <param name="call">A chamada.</param>
    /// <param name="operation">O que se tentou fazer (começa a mensagem de erro).</param>
    /// <param name="service">
    /// Serviço do <c>gameplay.proto</c>, que engines antigas não têm: entra na mensagem se vier UNIMPLEMENTED.
    /// </param>
    internal T Call<T>(Func<CallOptions, T> call, string operation, string? service = null)
    {
        ObjectDisposedException.ThrowIf(Volatile.Read(ref _disposed) != 0, this);
        try
        {
            return call(new CallOptions(deadline: DateTime.UtcNow + SyncTimeout));
        }
        catch (RpcException ex)
        {
            throw EngineException.From(ex, operation, service);
        }
    }

    /// <summary>Chamada assíncrona com prazo <see cref="AsyncTimeout"/>; erros gRPC viram <see cref="EngineException"/>.</summary>
    internal async Task<T> CallAsync<T>(Func<CallOptions, AsyncUnaryCall<T>> call, string operation, CancellationToken ct, string? service = null)
    {
        ObjectDisposedException.ThrowIf(Volatile.Read(ref _disposed) != 0, this);
        try
        {
            using var pending = call(new CallOptions(deadline: DateTime.UtcNow + AsyncTimeout, cancellationToken: ct));
            return await pending.ResponseAsync.ConfigureAwait(false);
        }
        catch (RpcException ex) when (ex.StatusCode == StatusCode.Cancelled && ct.IsCancellationRequested)
        {
            throw new OperationCanceledException(ct);
        }
        catch (RpcException ex)
        {
            throw EngineException.From(ex, operation, service);
        }
    }

    /// <summary>Enfileira uma linha de log para o núcleo (descarta as mais antigas se a fila encher).</summary>
    internal void PostLog(ScriptLogLevel level, string source, string message)
    {
        if (Volatile.Read(ref _disposed) != 0)
        {
            return;
        }

        var line = new Proto.LogRequest { Level = ScriptLog.LevelName(level), Source = source, Message = message };
        if (_logs is not null)
        {
            _logs.Writer.TryWrite(line);
            return;
        }

        try
        {
            EngineRpc.Log(line, new CallOptions(deadline: DateTime.UtcNow + AsyncTimeout));
        }
        catch (RpcException)
        {
            // Engine fechando: não há onde guardar a linha.
        }
    }

    private async Task PumpLogsAsync()
    {
        var ct = _disposing.Token;
        try
        {
            while (await _logs!.Reader.WaitToReadAsync(ct).ConfigureAwait(false))
            {
                while (_logs.Reader.TryRead(out var line))
                {
                    try
                    {
                        using var call = EngineRpc.LogAsync(line, new CallOptions(deadline: DateTime.UtcNow + TimeSpan.FromSeconds(2), cancellationToken: ct));
                        await call.ResponseAsync.ConfigureAwait(false);
                    }
                    catch (RpcException)
                    {
                        // Núcleo fora do ar: a linha já foi escrita no console local; não há onde guardar.
                    }
                }
            }
        }
        catch (OperationCanceledException)
        {
        }
    }

    /// <summary>Envia o que restou na fila de log (até 1 s) e fecha o canal.</summary>
    public void Dispose()
    {
        if (Interlocked.Exchange(ref _disposed, 1) != 0)
        {
            return;
        }

        if (_logs is null || _logPump is null)
        {
            _disposing.Dispose();
            return;
        }

        _logs.Writer.TryComplete();
        try
        {
            if (!_logPump.Wait(TimeSpan.FromSeconds(1)))
            {
                _disposing.Cancel();
                _logPump.Wait(TimeSpan.FromSeconds(1));
            }
        }
        catch (AggregateException)
        {
        }

        _disposing.Cancel();
        _disposing.Dispose();
        _channel?.Dispose();
    }
}
