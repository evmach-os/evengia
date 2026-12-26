using System.Diagnostics;
using System.Globalization;
using System.Reflection;
using System.Runtime.CompilerServices;
using System.Text;
using Evengia.Sdk;

namespace Evengia.ScriptHost;

/// <summary>Ponto de entrada do <c>evengia-scripthost</c>.</summary>
internal static class Program
{
    private const int ExitOk = 0;
    private const int ExitCompileError = 1;
    private const int ExitUsage = 2;
    private const int ExitNoEngine = 3;

    private static readonly TimeSpan OnceTimeout = TimeSpan.FromSeconds(15);

    public static async Task<int> Main(string[] args)
    {
        Console.OutputEncoding = Encoding.UTF8;
        CultureInfo.DefaultThreadCurrentUICulture = CultureInfo.GetCultureInfo("pt-BR");
        CultureInfo.CurrentUICulture = CultureInfo.GetCultureInfo("pt-BR");

        var options = HostOptions.Parse(args, out var error);
        if (options is null)
        {
            await Console.Error.WriteLineAsync($"evengia-scripthost: {error}");
            await Console.Error.WriteLineAsync("use --help para ver as opções");
            return ExitUsage;
        }

        if (options.Help)
        {
            Console.Out.WriteLine(HostOptions.Usage);
            return ExitOk;
        }

        if (options is { CompileDirectory: { } directory, Output: { } output })
        {
            return Compile(directory, output);
        }

        var log = new HostLog(options.Verbose);
        return options.Check ? Check(options, log) : await RunAsync(options, log);
    }

    /// <summary>
    /// <c>--check</c>: compila sem o núcleo. Diagnósticos na saída padrão
    /// (<c>arquivo(linha,coluna): error CS0000: mensagem</c>, caminho relativo à pasta de scripts); resumo na saída de
    /// erro. Código 1 se houver erro.
    /// </summary>
    [MethodImpl(MethodImplOptions.NoInlining)]
    private static int Check(HostOptions options, HostLog log)
    {
        SourceSet sources;
        try
        {
            sources = ScriptSources.Read(options.ScriptsDirectory);
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            Console.Error.WriteLine($"evengia-scripthost: {ex.Message}");
            return ExitUsage;
        }

        var compiler = new ScriptCompiler(options.ScriptsDirectory);
        var result = compiler.Compile(sources.Files);
        foreach (var d in result.Diagnostics)
        {
            log.Plain(d.ToString());
        }

        var time = result.Duration.TotalSeconds.ToString("0.00", CultureInfo.GetCultureInfo("pt-BR"));
        if (!result.Success)
        {
            Console.Error.WriteLine($"verificação: {result.ErrorCount} erro(s), {result.WarningCount} aviso(s) em {sources.Files.Count} arquivo(s) ({time} s)");
            return ExitCompileError;
        }

        var names = result.Scripts.Count == 0 ? "nenhum script" : string.Join(", ", result.Scripts.Select(s => s.Name));
        Console.Error.WriteLine($"verificação ok: {result.Scripts.Count} script(s) [{names}], {result.WarningCount} aviso(s) em {sources.Files.Count} arquivo(s) ({time} s)");
        return ExitOk;
    }

    /// <summary>
    /// <c>--compilar</c>: compila a pasta em Release e grava a DLL. Diagnósticos na saída de erro. A DLL é escrita ao
    /// lado, num arquivo temporário, e só então troca a antiga: nunca fica pela metade.
    /// </summary>
    [MethodImpl(MethodImplOptions.NoInlining)]
    private static int Compile(string directory, string output)
    {
        string? temporary = null;
        try
        {
            var sources = ScriptSources.Read(directory);
            if (sources.Files.Count == 0)
            {
                Console.Error.WriteLine($"evengia-scripthost: nenhum .cs em {directory}");
                return ExitCompileError;
            }

            if (Directory.Exists(output))
            {
                Console.Error.WriteLine($"evengia-scripthost: a saída {output} é uma pasta");
                return ExitCompileError;
            }

            var result = new ScriptCompiler(directory).Compile(sources.Files, Path.GetFileNameWithoutExtension(output));
            foreach (var d in result.Diagnostics)
            {
                Console.Error.WriteLine(d.ToString());
            }

            if (!result.Success)
            {
                return ExitCompileError;
            }

            Directory.CreateDirectory(Path.GetDirectoryName(output)!);
            temporary = $"{output}.{Environment.ProcessId}.tmp";
            File.WriteAllBytes(temporary, result.PeImage!);
            File.Move(temporary, output, overwrite: true);
            temporary = null;
            var names = result.Scripts.Count == 0 ? "nenhum script" : string.Join(", ", result.Scripts.Select(s => s.Name));
            Console.Out.WriteLine($"{output}: {result.Scripts.Count} script(s) [{names}] de {sources.Files.Count} arquivo(s)");
            return ExitOk;
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            Console.Error.WriteLine($"evengia-scripthost: {ex.Message}");
            return ExitCompileError;
        }
        finally
        {
            if (temporary is not null)
            {
                DeleteQuietly(temporary);
            }
        }
    }

    private static void DeleteQuietly(string path)
    {
        try
        {
            File.Delete(path);
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            Console.Error.WriteLine($"evengia-scripthost: sobrou o temporário {path}: {ex.Message}");
        }
    }

    private static async Task<int> RunAsync(HostOptions options, HostLog log)
    {
        if (!Directory.Exists(options.ScriptsDirectory))
        {
            await Console.Error.WriteLineAsync($"evengia-scripthost: pasta de scripts não encontrada: {options.ScriptsDirectory}");
            return ExitUsage;
        }

        using var shutdown = new CancellationTokenSource();
        Process? parent = null;
        if (options.ParentPid is int pid)
        {
            try
            {
                parent = Process.GetProcessById(pid);
            }
            catch (ArgumentException)
            {
                await Console.Error.WriteLineAsync($"evengia-scripthost: o processo pai {pid} não existe");
                return ExitUsage;
            }
        }

        string? key;
        if (options.KeyFromStdin)
        {
            // Quem escreve na entrada com UTF-8 do .NET Framework manda um BOM antes da primeira linha.
            key = (await Console.In.ReadLineAsync())?.Trim().TrimStart('\uFEFF');
            if (string.IsNullOrEmpty(key))
            {
                await Console.Error.WriteLineAsync("evengia-scripthost: --chave-stdin: a entrada padrão não trouxe a chave da API");
                return ExitUsage;
            }
        }
        else
        {
            key = EngineKey.Find(options.EngineAddress, options.ScriptsDirectory);
        }

        var started = Stopwatch.GetTimestamp();
        using var engine = new EngineClient(options.EngineAddress, new EngineClientOptions { SyncTimeout = options.SyncTimeout, Key = key });
        log.Attach(engine);
        using var runtime = new ScriptRuntime(options, log, engine);
        var session = new EngineSession(engine, runtime, options, log);
        runtime.StatusChanged += () => _ = session.ReportStatusAsync(shutdown.Token);

        var version = typeof(Program).Assembly.GetCustomAttribute<AssemblyInformationalVersionAttribute>()?.InformationalVersion ?? "?";
        var plus = version.IndexOf('+', StringComparison.Ordinal);
        log.Info($"evengia-scripthost {(plus > 0 ? version[..plus] : version)}: scripts em {options.ScriptsDirectory}, núcleo em {engine.Address}, tick a cada {options.TickEvery} passo(s){(options.Once ? ", modo --once" : string.Empty)}");

        log.Info(runtime.DescribeMode());

        Console.CancelKeyPress += (_, e) =>
        {
            if (!shutdown.IsCancellationRequested)
            {
                e.Cancel = true;
                log.Info("Ctrl+C: encerrando (de novo para sair na hora)");
                shutdown.Cancel();
            }
        };

        if (parent is not null)
        {
            _ = WatchParentAsync(parent, log, shutdown);
        }

        var loaded = await runtime.ReloadAsync(started, "início");
        if (options.Once && !loaded)
        {
            await runtime.ShutdownAsync();
            return ExitCompileError;
        }

        var firstTick = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        if (options.Once)
        {
            runtime.Dispatched += e =>
            {
                if (e.IsTick)
                {
                    // Roda na thread de despacho: nada mais é entregue depois deste tick.
                    runtime.SuppressEvents();
                    firstTick.TrySetResult();
                }
            };
        }
        else
        {
            runtime.WarmUpInBackground();
            runtime.StartWatching();
            StartConsoleCommands(runtime, session, log, shutdown);
        }

        var sessionTask = session.RunAsync(shutdown.Token);
        var exitCode = ExitOk;
        if (options.Once)
        {
            var finished = await Task.WhenAny(firstTick.Task, Task.Delay(OnceTimeout, shutdown.Token).ContinueWith(_ => { }, TaskScheduler.Default));
            if (finished != firstTick.Task)
            {
                log.Error($"--once: nenhum tick do núcleo em {OnceTimeout.TotalSeconds:0} s (núcleo fora do ar ou simulação pausada?)");
                exitCode = ExitNoEngine;
            }
            else
            {
                log.Info("--once: primeiro tick entregue; encerrando");
            }
        }
        else
        {
            await WaitForCancellationAsync(shutdown.Token);
        }

        shutdown.Cancel();
        await sessionTask;
        await runtime.ShutdownAsync();
        log.Info("host encerrado");
        return exitCode;
    }

    private static async Task WatchParentAsync(Process parent, HostLog log, CancellationTokenSource shutdown)
    {
        try
        {
            await parent.WaitForExitAsync(shutdown.Token);
            log.Info($"o processo pai ({parent.Id}) terminou; encerrando");
            await shutdown.CancelAsync();
        }
        catch (OperationCanceledException)
        {
        }
        catch (InvalidOperationException)
        {
            await shutdown.CancelAsync();
        }
    }

    /// <summary>Comandos pela entrada padrão: <c>recarregar</c>, <c>estado</c>, <c>sair</c>. Fim da entrada só para de ler.</summary>
    private static void StartConsoleCommands(ScriptRuntime runtime, EngineSession session, HostLog log, CancellationTokenSource shutdown)
    {
        var thread = new Thread(() =>
        {
            while (!shutdown.IsCancellationRequested)
            {
                string? line;
                try
                {
                    line = Console.In.ReadLine();
                }
                catch (Exception ex) when (ex is IOException or ObjectDisposedException or InvalidOperationException)
                {
                    return;
                }

                if (line is null)
                {
                    return;
                }

                // Quem escreve na entrada com UTF-8 do .NET Framework manda um BOM antes da primeira linha.
                switch (line.Trim().TrimStart('\uFEFF').ToLowerInvariant())
                {
                    case "":
                        break;
                    case "sair" or "q" or "quit" or "exit":
                        log.Info("comando 'sair': encerrando");
                        shutdown.Cancel();
                        return;
                    case "recarregar" or "r" or "reload":
                        _ = runtime.ReloadAsync(Stopwatch.GetTimestamp(), "comando recarregar", force: true);
                        break;
                    case "estado" or "s" or "status":
                        log.Info(runtime.DescribeStatus(session.IsConnected));
                        break;
                    default:
                        log.Info("comandos: recarregar (r), estado (s), sair (q)");
                        break;
                }
            }
        })
        {
            IsBackground = true,
            Name = "evengia-console",
        };
        thread.Start();
    }

    private static async Task WaitForCancellationAsync(CancellationToken ct)
    {
        try
        {
            await Task.Delay(Timeout.Infinite, ct);
        }
        catch (OperationCanceledException)
        {
        }
    }
}
