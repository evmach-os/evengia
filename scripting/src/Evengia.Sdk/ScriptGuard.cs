using System.ComponentModel;
using System.Diagnostics;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;

namespace Evengia.Sdk;

/// <summary>Um script passou do tempo máximo de uma chamada e foi interrompido.</summary>
/// <param name="limit">O tempo máximo.</param>
public sealed class ScriptTimeoutException(TimeSpan limit)
    : Exception($"passou de {limit.TotalMilliseconds:0} ms e foi interrompido (laço infinito?)")
{
    /// <summary>O tempo máximo.</summary>
    public TimeSpan Limit { get; } = limit;
}

/// <summary>
/// Verificações que o compilador da Evengia põe nos scripts, em cada volta de laço e em cada método: é o que deixa a
/// engine interromper um laço infinito e uma recursão sem fim, já que o .NET não interrompe threads. Não é para uso
/// direto.
/// </summary>
[EditorBrowsable(EditorBrowsableState.Never)]
public static partial class ScriptGuard
{
    /// <summary>Quantas vezes o limite vale para quem mal recebeu CPU (máquina cheia).</summary>
    private const int StarvedFactor = 10;

    private static readonly TimeSpan s_period = TimeSpan.FromMilliseconds(25);
    private static readonly List<Run> s_runs = [];
    private static Timer? s_watch;

    /// <summary>Alguma chamada em andamento passou do limite: só então as verificações fazem conta.</summary>
    private static volatile bool s_alert;

    [ThreadStatic]
    private static Run? t_run;

    /// <summary>Uma volta de laço.</summary>
    public static void Loop()
    {
        if (s_alert)
        {
            Check();
        }
    }

    /// <summary>Entrada de um método que chama outros.</summary>
    /// <exception cref="InsufficientExecutionStackException">A pilha está no fim (recursão sem parada).</exception>
    public static void Enter()
    {
        RuntimeHelpers.EnsureSufficientExecutionStack();
        if (s_alert)
        {
            Check();
        }
    }

    [MethodImpl(MethodImplOptions.NoInlining)]
    private static void Check()
    {
        if (t_run is { Late: true } run)
        {
            var spent = Stopwatch.GetElapsedTime(run.Started) - Stopwatch.GetElapsedTime(0, run.InEngine);
            if (spent >= run.Limit && (CpuTime() - run.CpuStarted >= run.Limit || spent >= run.Limit * StarvedFactor))
            {
                throw new ScriptTimeoutException(run.Limit);
            }
        }
    }

    /// <summary>Tempo gasto dentro da engine a pedido do script: não conta no limite.</summary>
    internal static void AddEngineTime(long ticks)
    {
        if (t_run is { } run)
        {
            run.InEngine += ticks;
        }
    }

    private static void Watch(object? state)
    {
        lock (s_runs)
        {
            foreach (var run in s_runs)
            {
                var started = Volatile.Read(ref run.Started);
                if (started != 0 && !run.Late && Stopwatch.GetElapsedTime(started) >= run.Limit)
                {
                    run.Late = true;
                    s_alert = true;
                }
            }
        }
    }

    private static TimeSpan CpuTime()
    {
        if (!OperatingSystem.IsWindows())
        {
            return TimeSpan.MaxValue;
        }

        return GetThreadTimes(GetCurrentThread(), out _, out _, out var kernel, out var user)
            ? TimeSpan.FromTicks(kernel + user)
            : TimeSpan.MaxValue;
    }

    [LibraryImport("kernel32.dll")]
    private static partial nint GetCurrentThread();

    [LibraryImport("kernel32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool GetThreadTimes(nint thread, out long created, out long exited, out long kernel, out long user);

    /// <summary>As chamadas de um host, uma de cada vez.</summary>
    internal sealed class Run : IDisposable
    {
        internal long Started;
        internal long InEngine;
        internal TimeSpan CpuStarted;
        internal volatile bool Late;

        internal Run()
        {
            lock (s_runs)
            {
                s_runs.Add(this);
                s_watch ??= new Timer(Watch, null, s_period, s_period);
            }
        }

        internal TimeSpan Limit { get; private set; }

        /// <summary>Começa a contar uma chamada nesta thread.</summary>
        internal void Begin(TimeSpan limit)
        {
            Limit = limit;
            InEngine = 0;
            CpuStarted = OperatingSystem.IsWindows() ? CpuTime() : TimeSpan.Zero;
            t_run = this;
            Volatile.Write(ref Started, Stopwatch.GetTimestamp());
        }

        /// <summary>Termina a chamada.</summary>
        internal void End()
        {
            t_run = null;
            Volatile.Write(ref Started, 0);
            if (Late)
            {
                lock (s_runs)
                {
                    Late = false;
                    s_alert = s_runs.Any(r => r.Late);
                }
            }
        }

        public void Dispose()
        {
            lock (s_runs)
            {
                s_runs.Remove(this);
                s_alert = s_runs.Any(r => r.Late);
                if (s_runs.Count == 0)
                {
                    s_watch?.Dispose();
                    s_watch = null;
                }
            }
        }
    }
}
