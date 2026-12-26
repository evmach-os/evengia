using System.Diagnostics;
using Evengia.Sdk;
using Grpc.Core;
using Proto = Evengia.Protocol.V1;

namespace Evengia.ScriptHost;

/// <summary>
/// Conexão com o núcleo: espera ele subir (retentativa com espera crescente), reporta o estado dos scripts, assina os
/// eventos (com tick a cada N passos), repassa tudo ao <see cref="ScriptRuntime"/> e reconecta se a conexão cair.
/// Scripts rodam (<c>OnStart</c>) enquanto há conexão e param (<c>OnStop</c>) quando ela cai.
/// </summary>
internal sealed class EngineSession
{
    private static readonly TimeSpan MinBackoff = TimeSpan.FromMilliseconds(250);
    private static readonly TimeSpan MaxBackoff = TimeSpan.FromSeconds(5);
    private static readonly TimeSpan ProbeTimeout = TimeSpan.FromSeconds(2);

    private readonly EngineClient _engine;
    private readonly ScriptRuntime _runtime;
    private readonly HostOptions _options;
    private readonly HostLog _log;
    private readonly SemaphoreSlim _reportGate = new(1, 1);
    private volatile bool _connected;

    public EngineSession(EngineClient engine, ScriptRuntime runtime, HostOptions options, HostLog log)
    {
        _engine = engine;
        _runtime = runtime;
        _options = options;
        _log = log;
    }

    /// <summary>Conectado ao núcleo agora?</summary>
    public bool IsConnected => _connected;

    /// <summary>Laço de conexão; termina quando <paramref name="ct"/> é cancelado.</summary>
    public async Task RunAsync(CancellationToken ct)
    {
        var backoff = MinBackoff;
        var attempts = 0;
        while (!ct.IsCancellationRequested)
        {
            EngineInfo info;
            try
            {
                using var probe = CancellationTokenSource.CreateLinkedTokenSource(ct);
                probe.CancelAfter(ProbeTimeout);
                info = await _engine.GetInfoAsync(probe.Token).ConfigureAwait(false);
            }
            catch (Exception ex) when (!ct.IsCancellationRequested && ex is EngineException or OperationCanceledException)
            {
                attempts++;
                if (attempts == 1)
                {
                    _log.Warn($"núcleo indisponível em {_engine.Address} ({Reason(ex)}); tentando de novo até ele subir");
                }
                else if (attempts % 20 == 0)
                {
                    _log.Info($"ainda aguardando o núcleo em {_engine.Address} ({attempts} tentativas)");
                }

                if (!await DelayAsync(backoff, ct).ConfigureAwait(false))
                {
                    break;
                }

                backoff = Next(backoff);
                continue;
            }
            catch (OperationCanceledException)
            {
                break;
            }

            attempts = 0;
            _connected = true;
            _log.Info($"conectado ao núcleo {_engine.Address}: projeto \"{info.ProjectName}\", cena \"{info.Scene}\", modo {info.Mode}, {info.Dim}, API v{info.ApiVersion} ({info.EngineVersion})");
            await ReportStatusAsync(ct).ConfigureAwait(false);
            _runtime.Start();

            var since = Stopwatch.GetTimestamp();
            var reason = await PumpEventsAsync(ct).ConfigureAwait(false);
            _connected = false;
            _runtime.Stop(reason);
            if (ct.IsCancellationRequested)
            {
                break;
            }

            _log.Warn($"conexão com o núcleo perdida ({reason}); os scripts pararam e o host vai reconectar");

            // Conexão que cai logo depois de abrir (núcleo sem Events, por exemplo) não pode virar laço apertado.
            backoff = Stopwatch.GetElapsedTime(since) > TimeSpan.FromSeconds(5) ? MinBackoff : Next(backoff);
            if (!await DelayAsync(backoff, ct).ConfigureAwait(false))
            {
                break;
            }
        }
    }

    /// <summary>Envia o estado atual dos scripts ao núcleo (<c>Scripts.ReportStatus</c>). Sem conexão, não faz nada.</summary>
    public async Task ReportStatusAsync(CancellationToken ct = default)
    {
        if (!_connected)
        {
            return;
        }

        try
        {
            await _reportGate.WaitAsync(ct).ConfigureAwait(false);
        }
        catch (OperationCanceledException)
        {
            return;
        }

        try
        {
            var status = _runtime.BuildStatus();
            using var call = _engine.ScriptsRpc.ReportStatusAsync(status, new CallOptions(deadline: DateTime.UtcNow + ProbeTimeout, cancellationToken: ct));
            await call.ResponseAsync.ConfigureAwait(false);
        }
        catch (RpcException ex) when (ex.StatusCode == StatusCode.Unimplemented)
        {
            _log.Debug("o núcleo não implementa Scripts.ReportStatus");
        }
        catch (RpcException ex)
        {
            _log.Debug($"não foi possível reportar o estado dos scripts: {ex.Status.StatusCode} {ex.Status.Detail}");
        }
        finally
        {
            _reportGate.Release();
        }
    }

    private async Task<string> PumpEventsAsync(CancellationToken ct)
    {
        try
        {
            var request = new Proto.SubscribeRequest { TickEvery = _options.TickEvery, Client = _runtime.HostName };
            using var call = _engine.EventsRpc.Subscribe(request, new CallOptions(cancellationToken: ct));
            while (await call.ResponseStream.MoveNext(ct).ConfigureAwait(false))
            {
                _runtime.Post(GameEvent.FromProto(call.ResponseStream.Current));
            }

            return "o núcleo encerrou o fluxo de eventos";
        }
        catch (RpcException) when (ct.IsCancellationRequested)
        {
            return "host encerrando";
        }
        catch (OperationCanceledException) when (ct.IsCancellationRequested)
        {
            return "host encerrando";
        }
        catch (RpcException ex) when (ex.StatusCode == StatusCode.Unimplemented)
        {
            _log.Error("o núcleo não implementa Events.Subscribe: os scripts não recebem ticks nem eventos");
            return "Events.Subscribe não implementado";
        }
        catch (RpcException ex) when (ex.StatusCode is StatusCode.Unavailable or StatusCode.Internal or StatusCode.Cancelled)
        {
            _log.Debug($"fim do fluxo de eventos: {ex.StatusCode} {ex.Status.Detail}");
            return "a conexão caiu";
        }
        catch (RpcException ex)
        {
            return string.IsNullOrWhiteSpace(ex.Status.Detail) ? ex.StatusCode.ToString() : $"{ex.StatusCode}: {ex.Status.Detail}";
        }
    }

    private static string Reason(Exception ex) => ex switch
    {
        EngineException e => e.Message,
        OperationCanceledException => "sem resposta em 2 s",
        _ => ex.Message,
    };

    private static TimeSpan Next(TimeSpan current) =>
        TimeSpan.FromTicks(Math.Min(current.Ticks * 2, MaxBackoff.Ticks));

    private static async Task<bool> DelayAsync(TimeSpan delay, CancellationToken ct)
    {
        try
        {
            await Task.Delay(delay, ct).ConfigureAwait(false);
            return true;
        }
        catch (OperationCanceledException)
        {
            return false;
        }
    }
}
