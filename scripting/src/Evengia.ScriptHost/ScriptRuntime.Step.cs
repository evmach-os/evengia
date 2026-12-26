using System.Diagnostics;
using System.Globalization;
using System.Reflection;
using System.Runtime.CompilerServices;
using Evengia.Sdk;

namespace Evengia.ScriptHost;

/// <summary>
/// O ponto fixo do passo, dentro do processo, com orçamento de tempo para todos os scripts juntos
/// (docs/CONTRATO-SCRIPTS.md §4). Os críticos rodam sempre e primeiro. Os outros recebem os eventos, na ordem em que
/// saíram, e depois o tick; quando o orçamento acaba, o resto fica para o passo seguinte: eventos na mesma ordem, e
/// ticks fundidos num só, com o <c>dt</c> somado, começando por quem espera há mais tempo. Pelo menos uma chamada que
/// não é crítica roda em todo passo, para ninguém esperar para sempre. No ritmo fixo não há orçamento: nada é adiado
/// pelo relógio, e o resultado é o mesmo em qualquer máquina. O mesmo algoritmo está em
/// <c>crates/scripts/src/roteiro.rs</c>.
/// </summary>
internal sealed partial class ScriptRuntime
{
    /// <summary>Passos de cada conta de adiamento; o aviso sai se um em cada dez adiar algo.</summary>
    private const int DeferWindow = 120;

    /// <summary>Intervalo mínimo entre avisos de adiamento.</summary>
    private static readonly TimeSpan DeferRepeat = TimeSpan.FromSeconds(30);

    // Só a thread do ponto fixo mexe nestes.
    private readonly Queue<GameEvent> _events = new();
    private long _firstEvent;
    private ulong _step;
    private double _time;
    private int _windowSteps;
    private int _deferredSteps;
    private long _warnedDefer;
    private readonly SortedSet<string> _deferredNames = new(StringComparer.Ordinal);

    /// <summary>Um ponto fixo: o que está na fila (início, troca de versão) e depois os eventos e ticks.</summary>
    /// <param name="events">Eventos novos, na ordem.</param>
    /// <param name="budget">Orçamento de tempo dos scripts neste passo; nulo = nada é adiado (ritmo fixo).</param>
    public void Pump(IReadOnlyList<GameEvent> events, TimeSpan? budget)
    {
        DrainQueue();
        if (_suppressEvents || !_running || _current is not { } version)
        {
            return;
        }

        var ticked = false;
        foreach (var e in events)
        {
            _step = e.Step;
            _time = e.Time;
            if (!e.IsTick)
            {
                _events.Enqueue(e);
                continue;
            }

            ticked = true;
            foreach (var instance in version.Instances)
            {
                instance.DueDt += e.Dt;
                // o tick devido e ainda não entregue continua devido: os dois viram um, com o tempo somado
                instance.TickDue |= (e.Step + (ulong)instance.Phase) % (ulong)instance.Info.Every == 0;
            }
        }

        var started = Stopwatch.GetTimestamp();
        var criticalCalls = 0;
        var normalCalls = 0;
        bool Spent() => budget is { } limit && normalCalls > 0 && Stopwatch.GetElapsedTime(started) >= limit;

        DeliverEvents(version, critical: true, () => false, ref criticalCalls);
        // Com o jogo parado o motor também é chamado, para eventos e recarga: tick, mesmo o adiado, só dentro de um passo.
        foreach (var instance in version.Instances.Where(i => i.Info.Critical && ticked))
        {
            DeliverTick(instance);
        }

        if (DeliverEvents(version, critical: false, Spent, ref normalCalls) && ticked)
        {
            // Quem mais esperou vai primeiro; no empate, a ordem de sempre.
            foreach (var instance in version.Instances.Where(i => !i.Info.Critical && i.TickDue && !i.Disabled).OrderByDescending(i => i.Waited).ToList())
            {
                if (Spent())
                {
                    break;
                }

                DeliverTick(instance);
                normalCalls++;
            }
        }

        DropDelivered(version);
        if (ticked && budget is { } b)
        {
            CountDeferred(version, b);
        }
    }

    /// <summary>Entrega os eventos pendentes, um de cada vez a todos. Falso = o orçamento acabou antes.</summary>
    private bool DeliverEvents(LoadedVersion version, bool critical, Func<bool> spent, ref int calls)
    {
        var number = _firstEvent;
        foreach (var e in _events)
        {
            foreach (var instance in version.Instances)
            {
                if (instance.Info.Critical != critical || instance.NextEvent > number)
                {
                    continue;
                }

                if (spent())
                {
                    return false;
                }

                instance.NextEvent = number + 1;
                if (!instance.Disabled && instance.Context is { } ctx)
                {
                    ctx.Step = e.Step;
                    ctx.Time = e.Time;
                    Invoke(instance, Callback.Event, e, 0f);
                    calls++;
                }
            }

            number++;
        }

        return true;
    }

    private void DeliverTick(ScriptInstance instance)
    {
        DeliverFiles(instance);
        if (!instance.TickDue || instance.Disabled || instance.Context is not { } ctx)
        {
            return;
        }

        var dt = instance.DueDt;
        instance.TickDue = false;
        instance.DueDt = 0f;
        instance.Waited = 0;
        ctx.Step = _step;
        ctx.Time = _time;
        ctx.Ticks++;
        Invoke(instance, Callback.Tick, null, dt);
    }

    private void DropDelivered(LoadedVersion version)
    {
        var keep = version.Instances.Count == 0 ? long.MaxValue : version.Instances.Min(i => i.NextEvent);
        while (_events.Count > 0 && _firstEvent < keep)
        {
            _events.Dequeue();
            _firstEvent++;
        }
    }

    /// <summary>Avisa, com os nomes, quando adiar vira rotina.</summary>
    private void CountDeferred(LoadedVersion version, TimeSpan budget)
    {
        var deferred = false;
        foreach (var instance in version.Instances)
        {
            if (instance is { TickDue: true, Disabled: false })
            {
                instance.Waited++;
                deferred = true;
                _deferredNames.Add(instance.Info.Name);
            }
        }

        _deferredSteps += deferred ? 1 : 0;
        if (++_windowSteps < DeferWindow)
        {
            return;
        }

        if (_deferredSteps >= DeferWindow / 10 && Stopwatch.GetElapsedTime(_warnedDefer) >= DeferRepeat)
        {
            _warnedDefer = Stopwatch.GetTimestamp();
            _log.Warn(string.Create(
                CultureInfo.InvariantCulture,
                $"os scripts passaram do orçamento de {budget.TotalMilliseconds:0.0} ms em {_deferredSteps} dos últimos {_windowSteps} passos; ticks adiados de: {string.Join(", ", _deferredNames)}"));
        }

        _windowSteps = 0;
        _deferredSteps = 0;
        _deferredNames.Clear();
    }

    /// <summary>Numa troca de versão, o script de mesmo nome herda os eventos ainda não entregues.</summary>
    private void InheritPending(LoadedVersion? old, LoadedVersion next)
    {
        var end = _firstEvent + _events.Count;
        foreach (var instance in next.Instances)
        {
            instance.NextEvent = old?.Instances.FirstOrDefault(i => i.Info.Name == instance.Info.Name)?.NextEvent ?? end;
        }
    }

    /// <summary>
    /// Compila (JIT) os métodos dos scripts ainda na carga, em segundo plano: a primeira vez de cada um não pesa no passo.
    /// </summary>
    [MethodImpl(MethodImplOptions.NoInlining)]
    private void Prepare(List<ScriptInstance> instances)
    {
        const BindingFlags All = BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.Instance | BindingFlags.Static | BindingFlags.DeclaredOnly;
        foreach (var type in instances.Select(i => i.Script.GetType().Assembly).Distinct().SelectMany(a => a.GetTypes()))
        {
            if (type.ContainsGenericParameters)
            {
                continue;
            }

            foreach (var method in type.GetMethods(All).Cast<MethodBase>().Concat(type.GetConstructors(All)))
            {
                if (method.IsAbstract || method.ContainsGenericParameters)
                {
                    continue;
                }

                try
                {
                    RuntimeHelpers.PrepareMethod(method.MethodHandle);
                }
                catch (Exception ex)
                {
                    // Só adianta trabalho: o que falhar aqui aparece, com a causa, quando o método for chamado.
                    _log.Debug($"preparo de {type.Name}.{method.Name}: {ex.Message}");
                }
            }
        }
    }
}
