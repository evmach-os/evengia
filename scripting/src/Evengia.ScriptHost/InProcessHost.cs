using System.Diagnostics;
using System.Globalization;
using System.Runtime;
using System.Runtime.ExceptionServices;
using System.Runtime.InteropServices;
using System.Text;
using Evengia.Sdk;
using Grpc.Core;
using Proto = Evengia.Protocol.V1;

namespace Evengia.ScriptHost;

/// <summary>
/// Host dentro do processo do jogo (<c>crates/scripts/src/csharp.rs</c> chama estas funções por hostfxr). Os scripts
/// rodam na thread que chama <see cref="Run"/>, no ponto fixo do passo; compilar e observar a pasta ficam em segundo
/// plano, como no host separado.
/// </summary>
internal sealed class InProcessHost
{
    private static readonly List<InProcessHost> s_open = [];
    private static readonly System.Collections.Concurrent.ConcurrentQueue<string> s_lateNames = new();
    private static int s_late;
    private static int s_prepared;

    private readonly EngineClient _engine;
    private readonly ScriptRuntime _runtime;
    private readonly HostLog _log;

    private InProcessHost(NativeEngine native, string directory, TimeSpan limit)
    {
        var invoker = new InProcessInvoker(native);
        _engine = new EngineClient(invoker);
        _log = new HostLog(verbose: false, console: false);
        _log.Attach(_engine);
        _runtime = new ScriptRuntime(HostOptions.InProcess(directory, limit), _log, _engine, invoker.Wake);
        _runtime.StatusChanged += Report;
        _runtime.Start();
    }

    /// <summary>Abre um host e começa a carregar os scripts. Devolve a referência dele, ou 0.</summary>
    [UnmanagedCallersOnly]
    public static unsafe nint Open(NativeEngine* native, byte* directory, int length, int limitMs)
    {
        try
        {
            Prepare();
            var started = Stopwatch.GetTimestamp();
            var host = new InProcessHost(*native, Encoding.UTF8.GetString(directory, length), TimeSpan.FromMilliseconds(limitMs));
            lock (s_open)
            {
                s_open.Add(host);
            }

            _ = Task.Run(() => host.LoadAsync(started));
            return GCHandle.ToIntPtr(GCHandle.Alloc(host));
        }
        catch (Exception ex)
        {
            Console.Error.WriteLine($"scripts C#: {ex}");
            return 0;
        }
    }

    /// <summary>
    /// Ponto fixo: troca pendente e eventos (mensagens <c>GameEvent</c>, cada uma com o tamanho antes), com o orçamento de
    /// tempo dos scripts neste passo em microssegundos.
    /// </summary>
    [UnmanagedCallersOnly]
    public static unsafe void Run(nint handle, byte* events, int length, int budgetUs)
    {
        var host = From(handle);
        InProcessInvoker.AtFixedPoint = true;
        try
        {
            var list = new List<GameEvent>();
            using var stream = new UnmanagedMemoryStream(events, length);
            while (stream.Position < length)
            {
                list.Add(GameEvent.FromProto(Proto.GameEvent.Parser.ParseDelimitedFrom(stream)));
            }

            host._runtime.Pump(list, budgetUs < 0 ? null : TimeSpan.FromMicroseconds(budgetUs));
            if (Volatile.Read(ref s_late) > 0)
            {
                Interlocked.Exchange(ref s_late, 0);
                var names = new List<string>();
                while (s_lateNames.TryDequeue(out var name))
                {
                    names.Add(name);
                }

                host._log.Info($"bibliotecas do .NET carregadas no meio do passo: {string.Join(", ", names)}");
            }
        }
        catch (Exception ex)
        {
            host._log.Error($"erro interno no ponto fixo: {ex}");
        }
        finally
        {
            InProcessInvoker.AtFixedPoint = false;
        }
    }

    /// <summary>Chama <c>OnStop</c> e solta o host.</summary>
    [UnmanagedCallersOnly]
    public static void Close(nint handle)
    {
        var host = From(handle);
        InProcessInvoker.AtFixedPoint = true;
        try
        {
            host._runtime.ShutdownNow();
            host._runtime.Dispose();
            host._engine.Dispose();
        }
        catch (Exception ex)
        {
            host._log.Error($"erro interno ao parar os scripts: {ex}");
        }
        finally
        {
            InProcessInvoker.AtFixedPoint = false;
            lock (s_open)
            {
                s_open.Remove(host);
            }

            GCHandle.FromIntPtr(handle).Free();
        }
    }

    private static InProcessHost From(nint handle) => (InProcessHost)GCHandle.FromIntPtr(handle).Target!;

    /// <summary>Uma vez por processo.</summary>
    private static void Prepare()
    {
        if (Interlocked.Exchange(ref s_prepared, 1) != 0)
        {
            return;
        }

        var portuguese = CultureInfo.GetCultureInfo("pt-BR");
        CultureInfo.DefaultThreadCurrentUICulture = portuguese;
        // Sem coletas que parem tudo no meio de um passo, enquanto a memória permitir.
        GCSettings.LatencyMode = GCLatencyMode.SustainedLowLatency;
        // Biblioteca que entra no meio do passo foi lida do disco com o jogo esperando: diz qual, para o aquecimento cobrir.
        AppDomain.CurrentDomain.AssemblyLoad += (_, e) =>
        {
            if (InProcessInvoker.AtFixedPoint)
            {
                Interlocked.Increment(ref s_late);
                s_lateNames.Enqueue(e.LoadedAssembly.GetName().Name ?? "?");
            }
        };
        // Uma exceção perdida numa thread ou num "async void" do script derrubaria o jogo.
        ExceptionHandling.SetUnhandledExceptionHandler(ex =>
        {
            InProcessHost[] open;
            lock (s_open)
            {
                open = [.. s_open];
            }

            foreach (var host in open)
            {
                host._log.Error($"exceção fora de OnTick/OnEvent (tarefa ou thread de um script): {host._runtime.Describe(ex)}");
            }

            return true;
        });
    }

    private async Task LoadAsync(long started)
    {
        try
        {
            _log.Info(_runtime.DescribeMode());
            var warm = Task.Run(() => Warmup.Run(_engine, _log));
            _runtime.BeforeFirstSwap = warm;
            await _runtime.ReloadAsync(started, "início").ConfigureAwait(false);
            _runtime.WarmUpInBackground();
            _runtime.StartWatching();
        }
        catch (ObjectDisposedException)
        {
            // Fechado no meio da carga.
        }
        catch (Exception ex)
        {
            _log.Error($"falha ao carregar os scripts: {ex}");
        }
    }

    private void Report()
    {
        try
        {
            _engine.ScriptsRpc.ReportStatus(_runtime.BuildStatus(), new CallOptions());
        }
        catch (RpcException ex)
        {
            _log.Debug($"estado dos scripts não chegou à engine: {ex.Status.Detail}");
        }
    }
}
