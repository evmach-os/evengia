using System.Globalization;
using System.Net;
using System.Net.Sockets;
using System.Text.Json;
using Microsoft.AspNetCore.Server.Kestrel.Core;

namespace Evengia.FakeEngine;

/// <summary>
/// Núcleo falso da Evengia: servidor gRPC em memória de todos os serviços do <c>engine.proto</c> e do
/// <c>gameplay.proto</c> (Kestrel em 127.0.0.1, HTTP/2 sem TLS), com simulação que avança em passos fixos e emite <c>tick</c>, entidades, câmeras,
/// variáveis, objetivos, regras da cena, histórico com desfazer, snapshots e o estado do host de scripts. Opcionalmente
/// abre uma API HTTP/1 de controle (JSON) para scripts de demonstração. Serve para demos e para os testes do host.
/// </summary>
public sealed class FakeEngineServer : IAsyncDisposable
{
    private readonly WebApplication _app;
    private readonly FakeWorld _world;
    private readonly TaskCompletionSource _stopped = new(TaskCreationOptions.RunContinuationsAsynchronously);
    private int _stopping;

    private FakeEngineServer(WebApplication app, FakeWorld world, int port, int? controlPort)
    {
        _app = app;
        _world = world;
        Port = port;
        ControlPort = controlPort;
    }

    /// <summary>Porta gRPC.</summary>
    public int Port { get; }

    /// <summary>Porta da API HTTP de controle (nulo = desligada).</summary>
    public int? ControlPort { get; }

    /// <summary>Endereço para o host de scripts (<c>--engine</c> ou <c>EVENGIA_API</c>): <c>tcp://127.0.0.1:porta</c>.</summary>
    public string Address => string.Create(CultureInfo.InvariantCulture, $"tcp://127.0.0.1:{Port}");

    /// <summary>Termina quando o servidor parou (inclusive por <c>POST /sair</c>).</summary>
    public Task Completion => _stopped.Task;

    /// <summary>Passo atual da simulação.</summary>
    public ulong Step => _world.Step;

    /// <summary>Tempo simulado, s.</summary>
    public double Time => _world.Time;

    /// <summary>Simulação rodando?</summary>
    public bool Playing => _world.Playing;

    /// <summary>Clientes assinando os eventos agora.</summary>
    public int Subscribers => _world.SubscriberCount;

    /// <summary>Último estado reportado pelo host de scripts (nulo se nenhum ainda).</summary>
    public FakeScriptStatus? ScriptStatus => _world.ScriptStatusSnapshot();

    /// <summary>Variáveis de jogo (bool, long, double, string, float[3] para Vec3, ou lista).</summary>
    public IReadOnlyDictionary<string, object?> Vars => _world.VarsSnapshot();

    /// <summary>Linhas de log recebidas e geradas.</summary>
    public IReadOnlyList<FakeLogLine> Logs => _world.LogsSnapshot();

    /// <summary>Operações de cena aplicadas.</summary>
    public IReadOnlyList<FakeAppliedOp> AppliedOps => _world.OpsSnapshot();

    /// <summary>Ações nomeadas recebidas.</summary>
    public IReadOnlyList<FakeAction> Actions => _world.ActionsSnapshot();

    /// <summary>Eventos de jogo disparados (por clientes e pelo mundo de demonstração), sem os ticks.</summary>
    public IReadOnlyList<FakeEvent> Events => _world.EventsSnapshot();

    /// <summary>Sobe o servidor.</summary>
    /// <exception cref="IOException">Porta ocupada.</exception>
    public static async Task<FakeEngineServer> StartAsync(FakeEngineOptions? options = null, CancellationToken ct = default)
    {
        options ??= new FakeEngineOptions();
        var port = options.Port == 0 ? FreePort() : options.Port;
        int? controlPort = options.ControlPort is null ? null : options.ControlPort == 0 ? FreePort() : options.ControlPort;

        var world = new FakeWorld(options);
        var builder = WebApplication.CreateSlimBuilder(new WebApplicationOptions { ContentRootPath = AppContext.BaseDirectory });
        builder.Logging.ClearProviders();
        builder.Logging.AddSimpleConsole(o => o.SingleLine = true);
        builder.Logging.SetMinimumLevel(LogLevel.Warning);
        builder.Logging.AddFilter("Grpc", LogLevel.Error);
        builder.Logging.AddFilter("Microsoft.AspNetCore.Server.Kestrel", LogLevel.Error);
        builder.Services.Configure<HostOptions>(o => o.ShutdownTimeout = TimeSpan.FromSeconds(3));
        builder.WebHost.ConfigureKestrel(kestrel =>
        {
            kestrel.Listen(IPAddress.Loopback, port, listen => listen.Protocols = HttpProtocols.Http2);
            if (controlPort is int control)
            {
                kestrel.Listen(IPAddress.Loopback, control, listen => listen.Protocols = HttpProtocols.Http1);
            }
        });
        builder.Services.AddGrpc(o =>
        {
            o.MaxReceiveMessageSize = 64 << 20;
            o.MaxSendMessageSize = 64 << 20;
            o.EnableDetailedErrors = true;
        });
        builder.Services.AddSingleton(world);

        var app = builder.Build();
        app.MapGrpcService<EngineService>();
        app.MapGrpcService<SimulationService>();
        app.MapGrpcService<EntitiesService>();
        app.MapGrpcService<SceneService>();
        app.MapGrpcService<CamerasService>();
        app.MapGrpcService<GameService>();
        app.MapGrpcService<SnapshotsService>();
        app.MapGrpcService<MediaService>();
        app.MapGrpcService<EventsService>();
        app.MapGrpcService<ScriptsService>();
        app.MapGrpcService<InputService>();
        app.MapGrpcService<AudioService>();
        app.MapGrpcService<UiService>();
        app.MapGrpcService<PhysicsService>();
        app.MapGrpcService<AnimationService>();
        app.MapGrpcService<GameplayService>();

        var server = new FakeEngineServer(app, world, port, controlPort);
        if (controlPort is not null)
        {
            server.MapControl();
        }

        try
        {
            await app.StartAsync(ct).ConfigureAwait(false);
        }
        catch (Exception ex) when (ex is IOException or SocketException or InvalidOperationException)
        {
            await app.DisposeAsync().ConfigureAwait(false);
            world.Dispose();
            throw new IOException($"não foi possível abrir 127.0.0.1:{port}{(controlPort is null ? string.Empty : $" e {controlPort}")}: {ex.Message}", ex);
        }

        world.Start();
        return server;
    }

    /// <summary>Lê uma variável (nulo se não existe).</summary>
    public object? GetVar(string name) => _world.VarSnapshot(name);

    /// <summary>A variável existe?</summary>
    public bool HasVar(string name) => _world.HasVar(name);

    /// <summary>Grava uma variável (nulo apaga).</summary>
    public void SetVar(string name, object? value) => _world.SetVarFromHost(name, value);

    /// <summary>Dispara um evento de jogo para os assinantes.</summary>
    public void FireEvent(string type, string source = "", string target = "", IReadOnlyDictionary<string, object?>? data = null) =>
        _world.FireFromHost(type, source, target, data);

    /// <summary>Define a entrada de um jogador (vale até a próxima troca). Nomes como no núcleo: <c>e</c>, <c>espaco</c>, <c>esquerdo</c>, <c>sul</c>, <c>lx</c>.</summary>
    public void SetInput(FakeInput input, uint player = 0) => _world.SetInput(player, input);

    /// <summary>Play.</summary>
    public void Play() => _world.Play();

    /// <summary>Pausa.</summary>
    public void Pause() => _world.Pause();

    /// <summary>Avança passos na hora (emitindo os ticks).</summary>
    public void Advance(uint steps = 1) => _world.Advance(steps);

    /// <summary>
    /// Espera até <paramref name="condition"/> ficar verdadeira (checa a cada mudança de variável/estado de script e a
    /// cada 10 ms). Devolve falso se o tempo acabar.
    /// </summary>
    public async Task<bool> WaitUntilAsync(Func<FakeEngineServer, bool> condition, TimeSpan timeout, CancellationToken ct = default)
    {
        ArgumentNullException.ThrowIfNull(condition);
        using var cts = CancellationTokenSource.CreateLinkedTokenSource(ct);
        cts.CancelAfter(timeout);
        try
        {
            while (!condition(this))
            {
                await Task.Delay(10, cts.Token).ConfigureAwait(false);
            }

            return true;
        }
        catch (OperationCanceledException) when (!ct.IsCancellationRequested)
        {
            return condition(this);
        }
    }

    /// <summary>Para a simulação, encerra os fluxos de eventos e o servidor.</summary>
    public async Task StopAsync()
    {
        if (Interlocked.Exchange(ref _stopping, 1) != 0)
        {
            await _stopped.Task.ConfigureAwait(false);
            return;
        }

        try
        {
            await _world.StopAsync().ConfigureAwait(false);
            await _app.StopAsync().ConfigureAwait(false);
            await _app.DisposeAsync().ConfigureAwait(false);
            _world.Dispose();
        }
        finally
        {
            _stopped.TrySetResult();
        }
    }

    /// <inheritdoc />
    public async ValueTask DisposeAsync() => await StopAsync().ConfigureAwait(false);

    private static int FreePort()
    {
        using var listener = new TcpListener(IPAddress.Loopback, 0);
        listener.Start();
        return ((IPEndPoint)listener.LocalEndpoint).Port;
    }

    /// <summary>API HTTP/1 de controle (JSON), só na porta de controle.</summary>
    private void MapControl()
    {
        var host = string.Create(CultureInfo.InvariantCulture, $"*:{ControlPort}");
        var api = _app.MapGroup(string.Empty).RequireHost(host);

        api.MapGet("/estado", () => Results.Json(new
        {
            passo = _world.Step,
            tempo = _world.Time,
            rodando = _world.Playing,
            assinantes = _world.SubscriberCount,
            vars = _world.VarsSnapshot(),
            scripts = _world.ScriptStatusSnapshot(),
            operacoes = _world.OpsSnapshot().Count,
            acoes = _world.ActionsSnapshot().Count,
            eventos = _world.EventsSnapshot().Count,
        }));
        api.MapGet("/vars", () => Results.Json(_world.VarsSnapshot()));
        api.MapGet("/vars/{nome}", (string nome) => _world.HasVar(nome)
            ? Results.Json(new { nome, valor = _world.VarSnapshot(nome) })
            : Results.NotFound(new { erro = $"variável \"{nome}\" não existe" }));
        api.MapPost("/vars/{nome}", async (string nome, HttpRequest request) =>
        {
            using var doc = await JsonDocument.ParseAsync(request.Body).ConfigureAwait(false);
            _world.SetVarFromHost(nome, doc.RootElement.Clone());
            return Results.Json(new { nome, valor = _world.VarSnapshot(nome) });
        });
        api.MapGet("/scripts", () => _world.ScriptStatusSnapshot() is { } status ? Results.Json(status) : Results.NoContent());
        api.MapGet("/logs", (int? max) => Results.Json(_world.LogsSnapshot().TakeLast(Math.Clamp(max ?? 100, 1, 2000)).Select(l => l.ToString())));
        api.MapGet("/entidades", () => Results.Json(_world.EntitiesSnapshot()));
        api.MapGet("/operacoes", () => Results.Json(_world.OpsSnapshot()));
        api.MapGet("/acoes", () => Results.Json(_world.ActionsSnapshot()));
        api.MapGet("/eventos", () => Results.Json(_world.EventsSnapshot()));
        api.MapPost("/eventos", async (HttpRequest request) =>
        {
            using var doc = await JsonDocument.ParseAsync(request.Body).ConfigureAwait(false);
            var root = doc.RootElement;
            string Text(string name) => root.TryGetProperty(name, out var p) && p.ValueKind == JsonValueKind.String ? p.GetString()! : string.Empty;
            var type = Text("tipo");
            if (type.Length == 0)
            {
                return Results.BadRequest(new { erro = "campo \"tipo\" obrigatório" });
            }

            Dictionary<string, object?>? data = null;
            if (root.TryGetProperty("dados", out var dados) && dados.ValueKind == JsonValueKind.Object)
            {
                data = dados.EnumerateObject().ToDictionary(p => p.Name, p => (object?)p.Value.Clone(), StringComparer.Ordinal);
            }

            _world.FireFromHost(type, Text("origem"), Text("alvo"), data);
            return Results.Accepted();
        });
        api.MapGet("/jogo", () => Results.Json(_world.GameplaySnapshot()));
        api.MapPost("/entrada", async (HttpRequest request) =>
        {
            using var doc = await JsonDocument.ParseAsync(request.Body).ConfigureAwait(false);
            var root = doc.RootElement;
            string[] Names(string name) => root.TryGetProperty(name, out var p) && p.ValueKind == JsonValueKind.Array
                ? p.EnumerateArray().Where(v => v.ValueKind == JsonValueKind.String).Select(v => v.GetString()!).ToArray()
                : [];
            var axes = root.TryGetProperty("eixos", out var eixos) && eixos.ValueKind == JsonValueKind.Object
                ? eixos.EnumerateObject().Where(p => p.Value.ValueKind == JsonValueKind.Number).ToDictionary(p => p.Name, p => p.Value.GetSingle(), StringComparer.Ordinal)
                : [];
            var player = root.TryGetProperty("jogador", out var j) && j.TryGetUInt32(out var n) ? n : 0;
            if (player >= FakeWorld.MaxPlayers)
            {
                return Results.BadRequest(new { erro = $"jogador {player} não existe (0 a {FakeWorld.MaxPlayers - 1})" });
            }

            _world.SetInput(player, new FakeInput(Names("teclas"), Names("mouse"), Names("botoes"), axes));
            return Results.Accepted();
        });
        api.MapPost("/play", () => Results.Json(new { rodando = _world.Play().Playing }));
        api.MapPost("/pausa", () => Results.Json(new { rodando = _world.Pause().Playing }));
        api.MapPost("/sair", () =>
        {
            _ = Task.Run(async () =>
            {
                await Task.Delay(100).ConfigureAwait(false);
                await StopAsync().ConfigureAwait(false);
            });
            return Results.Accepted();
        });
    }
}
