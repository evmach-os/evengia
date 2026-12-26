using System.Runtime.CompilerServices;
using System.Runtime.Loader;
using Evengia.Sdk;

namespace Evengia.ScriptHost;

/// <summary>Uma instância de script carregada, com o contexto da execução atual.</summary>
internal sealed class ScriptInstance(ScriptTypeInfo info, IGameScript script)
{
    public ScriptTypeInfo Info { get; } = info;

    public IGameScript Script { get; } = script;

    /// <summary>Contexto do <c>OnStart</c> atual (nulo enquanto parado).</summary>
    public ScriptContext? Context { get; set; }

    /// <summary>Cancelado antes do <c>OnStop</c>.</summary>
    public CancellationTokenSource? Stopping { get; set; }

    /// <summary>Falhas seguidas por callback (para resumir o log de um erro que se repete a cada tick).</summary>
    public int[] FailStreak { get; } = new int[5];

    /// <summary>Estouros seguidos do tempo máximo, por callback.</summary>
    public int[] Timeouts { get; } = new int[5];

    /// <summary>
    /// Chamadas seguidas dentro do tempo que faltam para o callback voltar a ter tolerância. Zero = a próxima demora é
    /// tolerada até <see cref="HostOptions.LoadLimit"/>.
    /// </summary>
    public int[] Strict { get; } = new int[5];

    /// <summary>Número do próximo evento a entregar (dentro do processo).</summary>
    public long NextEvent { get; set; }

    /// <summary>Desencontro entre os scripts com o mesmo <see cref="ScriptTypeInfo.Every"/>, pela ordem de execução.</summary>
    public int Phase { get; set; }

    /// <summary>Tempo simulado desde o último tick entregue.</summary>
    public float DueDt { get; set; }

    /// <summary>Há um tick a entregar.</summary>
    public bool TickDue { get; set; }

    /// <summary>Passos seguidos em que o tick foi adiado.</summary>
    public int Waited { get; set; }

    public int WindowTicks { get; set; }

    public int HeavyTicks { get; set; }

    public TimeSpan WorstTick { get; set; }

    /// <summary>Começo da conta de peso atual (<see cref="System.Diagnostics.Stopwatch"/>).</summary>
    public long WindowStart { get; set; }

    /// <summary>Quando saiu o último aviso de peso (<see cref="System.Diagnostics.Stopwatch"/>).</summary>
    public long WarnedHeavy { get; set; }

    /// <summary>Desligado por estourar o tempo; volta na próxima recarga.</summary>
    public bool Disabled { get; set; }
}

/// <summary>
/// Uma versão compilada dos scripts: o <see cref="AssemblyLoadContext"/> coletável e as instâncias. Só a thread de
/// despacho mexe nas instâncias.
/// </summary>
internal sealed class LoadedVersion
{
    private AssemblyLoadContext? _context;
    private List<ScriptInstance>? _instances;

    public LoadedVersion(int number, AssemblyLoadContext context, List<ScriptInstance> instances)
    {
        Number = number;
        _context = context;
        _instances = instances;
        Names = instances.Select(i => i.Info.Name).ToList().AsReadOnly();
        foreach (var group in instances.Where(i => i.Info.Every > 1).GroupBy(i => i.Info.Every))
        {
            var phase = 0;
            foreach (var instance in group)
            {
                instance.Phase = phase++ % group.Key;
            }
        }
    }

    public int Number { get; }

    /// <summary>Nomes dos scripts, na ordem de execução.</summary>
    public IReadOnlyList<string> Names { get; }

    public IReadOnlyList<ScriptInstance> Instances => (IReadOnlyList<ScriptInstance>?)_instances ?? [];

    /// <summary>
    /// Solta as instâncias e descarrega o contexto. Devolve uma referência fraca ao contexto para confirmar, com o GC,
    /// que ele saiu mesmo da memória.
    /// </summary>
    [MethodImpl(MethodImplOptions.NoInlining)]
    public WeakReference? Release()
    {
        var context = Interlocked.Exchange(ref _context, null);
        var instances = Interlocked.Exchange(ref _instances, null);
        if (instances is not null)
        {
            foreach (var instance in instances)
            {
                instance.Context = null;
                instance.Stopping?.Dispose();
                instance.Stopping = null;
            }

            instances.Clear();
        }

        if (context is null)
        {
            return null;
        }

        var weak = new WeakReference(context, trackResurrection: true);
        try
        {
            context.Unload();
        }
        catch (InvalidOperationException)
        {
            // Já descarregando.
        }

        return weak;
    }
}
