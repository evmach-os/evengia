using System.Collections.Concurrent;
using System.Diagnostics;
using System.Globalization;
using System.Reflection;
using System.Runtime.CompilerServices;
using System.Runtime.Loader;
using System.Security.Cryptography;
using Evengia.Sdk;
using Proto = Evengia.Protocol.V1;

namespace Evengia.ScriptHost;

/// <summary>
/// Roda os scripts: compila a pasta inteira, carrega cada versão num <see cref="AssemblyLoadContext"/> coletável,
/// recarrega ao salvar (debounce, compila fora da thread de jogo, troca entre dois eventos) e entrega ticks e eventos
/// numa única thread de despacho. Se a compilação falhar, a versão anterior continua rodando e os erros vão para o
/// log e para o estado reportado ao núcleo. Se a pasta tem a DLL pronta (<see cref="PrecompiledScripts.FileName"/>), roda
/// a DLL: não compila, não observa os <c>.cs</c> e não toca no Roslyn.
/// </summary>
internal sealed partial class ScriptRuntime : IDisposable
{
    /// <summary>Ticks na fila acima disso são fundidos (o dt se acumula no próximo) para o jogo não ficar para trás.</summary>
    private const int MaxQueuedTicks = 120;

    /// <summary>Tick que já pesa no passo.</summary>
    private static readonly TimeSpan HeavyTick = TimeSpan.FromMilliseconds(2);

    /// <summary>Ticks de cada conta de peso; o aviso sai se um em cada dez passar de <see cref="HeavyTick"/>.</summary>
    private const int HeavyWindow = 120;

    /// <summary>Intervalo mínimo entre avisos de peso do mesmo script.</summary>
    private static readonly TimeSpan HeavyRepeat = TimeSpan.FromSeconds(5);

    /// <summary>Scripts pesados agora, com o pior tick da última conta: vão no estado, para o painel de desempenho.</summary>
    private readonly SortedDictionary<string, TimeSpan> _heavy = new(StringComparer.Ordinal);

    /// <summary>
    /// Depois de uma chamada demorada, quantas seguintes têm o teto curto. A primeira demora é tolerada: costuma ser a
    /// estreia de um caminho do código (o .NET compila e carrega na hora), e interrompê-la quebraria um script certo.
    /// </summary>
    private const int StrictCalls = 600;

    /// <summary>Estouros seguidos do tempo máximo que desligam o script.</summary>
    private const int MaxTimeouts = 3;

    private static readonly TimeSpan SlowCallWarning = TimeSpan.FromSeconds(1);

    private readonly HostOptions _options;
    private readonly HostLog _log;
    private readonly EngineClient _engine;
    private readonly string _root;

    /// <summary>DLL pronta em uso, ou nulo se os scripts vêm dos fontes.</summary>
    private readonly string? _precompiled;
    private readonly BlockingCollection<WorkItem> _queue = new(new ConcurrentQueue<WorkItem>());
    /// <summary>Thread de despacho do host separado; nulo dentro do processo, onde quem despacha é <see cref="Pump"/>.</summary>
    private readonly Thread? _dispatcher;

    /// <summary>Dentro do processo: pede um ponto fixo à engine quando algo entra na fila.</summary>
    private readonly Action? _wake;
    private readonly ScriptGuard.Run _guard = new();
    private readonly SemaphoreSlim _reloadGate = new(1, 1);
    private readonly CancellationTokenSource _lifetime = new();
    private readonly CancellationToken _lifetimeToken;
    private readonly object _statusLock = new();
    private readonly object _pendingLock = new();
    private readonly object _droppedLock = new();
    private readonly Timer _watchdog;

    // Só a thread de despacho mexe nestes dois.
    private LoadedVersion? _current;
    private bool _running;

    // Criado só quando se compila: com a DLL pronta, o Roslyn nem é carregado.
    private readonly object _compilerLock = new();
    private ScriptCompiler? _compiler;

    // Protegidos por _reloadGate.
    private string? _lastHash;
    private int _versionCounter;
    private bool _everLoaded;

    // Protegidos por _statusLock.
    private string _state = "ok";
    private IReadOnlyList<string> _scriptNames = [];
    private IReadOnlyList<ScriptDiagnostic> _diagnostics = [];
    private long _lastReloadMs;
    private uint _reloadCount;

    // Debounce do watcher (protegidos por _pendingLock).
    private CancellationTokenSource? _pendingChange;
    private long _pendingFirst;
    private FileSystemWatcher? _watcher;

    // Fusão de ticks atrasados (protegidos por _droppedLock).
    private int _queuedTicks;
    private float _droppedDt;
    private int _droppedTicks;
    private bool _warnedBacklog;

    // Vigia de chamadas lentas.
    private long _callStart;
    private string _callName = string.Empty;
    private int _callWarned;
    private int _stopped;
    private volatile bool _suppressEvents;

    /// <param name="options">Opções.</param>
    /// <param name="log">Log.</param>
    /// <param name="engine">Cliente da engine.</param>
    /// <param name="wake">Dentro do processo: pede um ponto fixo (e então <see cref="Pump"/> despacha). Nulo = thread própria.</param>
    public ScriptRuntime(HostOptions options, HostLog log, EngineClient engine, Action? wake = null)
    {
        _options = options;
        _log = log;
        _engine = engine;
        _root = options.ScriptsDirectory;
        var ready = Path.Combine(_root, PrecompiledScripts.FileName);
        _precompiled = File.Exists(ready) ? ready : null;
        _lifetimeToken = _lifetime.Token;
        _wake = wake;
        if (wake is null)
        {
            _dispatcher = new Thread(DispatchLoop) { IsBackground = true, Name = "evengia-scripts" };
            _dispatcher.Start();
        }

        _watchdog = new Timer(CheckSlowCall, null, TimeSpan.FromMilliseconds(250), TimeSpan.FromMilliseconds(250));
    }

    /// <summary>Estado mudou (compilação, recarga): o host reporta ao núcleo.</summary>
    public event Action? StatusChanged;

    /// <summary>Trabalho que precisa acabar antes de os scripts entrarem no jogo (o aquecimento).</summary>
    public Task BeforeFirstSwap { get; set; } = Task.CompletedTask;

    /// <summary>Chamado na thread de despacho depois de entregar cada evento a todos os scripts.</summary>
    public event Action<GameEvent>? Dispatched;

    public string HostName => _wake is null
        ? string.Create(CultureInfo.InvariantCulture, $"evengia-scripthost/{Environment.ProcessId}")
        : "csharp (no processo)";

    /// <summary>A última compilação deu certo?</summary>
    public bool IsOk
    {
        get
        {
            lock (_statusLock)
            {
                return _state == "ok";
            }
        }
    }

    // ------------------------------------------------------------------ compilação e recarga

    /// <summary>
    /// Lê, compila e (se compilar) troca a versão em execução. Devolve falso se houve erro. Não recompila se o
    /// conteúdo não mudou, a menos que <paramref name="force"/>.
    /// </summary>
    /// <param name="firstChange">Timestamp (<see cref="Stopwatch"/>) do primeiro evento de arquivo, para medir a recarga de ponta a ponta.</param>
    /// <param name="reason">Motivo, para o log: "início", "salvamento", "comando recarregar".</param>
    /// <param name="force">Recompila mesmo sem mudança.</param>
    public async Task<bool> ReloadAsync(long firstChange, string reason, bool force = false)
    {
        try
        {
            await _reloadGate.WaitAsync(_lifetimeToken).ConfigureAwait(false);
        }
        catch (OperationCanceledException)
        {
            return false;
        }

        try
        {
            SourceSet? sources = null;
            byte[] image = [];
            string hash;
            try
            {
                if (_precompiled is not null)
                {
                    image = await File.ReadAllBytesAsync(_precompiled, _lifetimeToken).ConfigureAwait(false);
                    hash = Convert.ToHexString(SHA256.HashData(image));
                }
                else
                {
                    sources = ScriptSources.Read(_root);
                    hash = sources.Hash;
                }
            }
            catch (OperationCanceledException)
            {
                return false;
            }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
            {
                Fail([new ScriptDiagnostic("error", "EVS0008", $"não foi possível ler os scripts: {ex.Message}", string.Empty, 0, 0)], reason, what: "a leitura dos scripts");
                return false;
            }

            if (!force && hash == _lastHash)
            {
                _log.Debug($"{reason}: os scripts não mudaram de conteúdo; nada a recarregar");
                return IsOk;
            }

            _lastHash = hash;
            var number = ++_versionCounter;
            var result = sources is null ? PrecompiledScripts.AsResult(image) : CompileSources(sources.Files);
            if (!result.Success)
            {
                Fail(result.Diagnostics, reason, result.Duration);
                return false;
            }

            var loadStart = Stopwatch.GetTimestamp();
            var version = Load(result, number, out var loadErrors);
            if (version is null)
            {
                Fail(loadErrors, reason, result.Duration, "a carga dos scripts");
                return false;
            }

            foreach (var warning in result.Diagnostics)
            {
                _log.Warn(warning.ToString());
            }

            await BeforeFirstSwap.ConfigureAwait(false);
            var swapStart = Stopwatch.GetTimestamp();
            var done = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
            if (!TryPost(new SwapItem(version, done)))
            {
                version.Release();
                return false;
            }

            await done.Task.ConfigureAwait(false);
            var end = Stopwatch.GetTimestamp();
            var total = Stopwatch.GetElapsedTime(firstChange, end);
            var swap = Stopwatch.GetElapsedTime(swapStart, end);
            var load = Stopwatch.GetElapsedTime(loadStart, swapStart);
            var isReload = _everLoaded;
            _everLoaded = true;
            uint count;
            lock (_statusLock)
            {
                _state = "ok";
                _scriptNames = version.Names;
                _heavy.Clear();
                _diagnostics = result.Diagnostics;
                _lastReloadMs = (long)Math.Round(total.TotalMilliseconds);
                if (isReload)
                {
                    _reloadCount++;
                }

                count = _reloadCount;
            }

            var names = version.Names.Count == 0 ? "nenhum script" : string.Join(", ", version.Names);
            var title = isReload ? $"recarga #{count} (v{number})" : $"carga inicial (v{number})";
            _log.Info(string.Create(
                CultureInfo.InvariantCulture,
                $"{title}: {version.Names.Count} script(s) [{names}] em {total.TotalMilliseconds:0} ms desde o {reason} " +
                $"({(_precompiled is null ? $"compilação {result.Duration.TotalMilliseconds:0} ms" : "DLL pronta")}, carga {load.TotalMilliseconds:0} ms, troca {swap.TotalMilliseconds:0} ms)"));
            if (version.Names.Count == 0)
            {
                _log.Warn($"nenhuma classe implementa IGameScript em {_precompiled ?? _root}");
            }

            RaiseStatusChanged();
            return true;
        }
        finally
        {
            _reloadGate.Release();
        }
    }

    private void Fail(IReadOnlyList<ScriptDiagnostic> diagnostics, string reason, TimeSpan? compileTime = null, string what = "a compilação")
    {
        var errors = diagnostics.Count(d => d.IsError);
        var time = compileTime is { } t ? string.Create(CultureInfo.InvariantCulture, $" em {t.TotalMilliseconds:0} ms") : string.Empty;
        var keeping = _everLoaded ? "a versão anterior continua rodando" : "nenhum script rodando";
        _log.Error($"{what} falhou ({reason}){time}: {errors} erro(s); {keeping}");
        foreach (var d in diagnostics)
        {
            if (d.IsError)
            {
                _log.Error(d.ToString());
            }
            else
            {
                _log.Warn(d.ToString());
            }
        }

        lock (_statusLock)
        {
            _state = "error";
            _diagnostics = diagnostics;
        }

        RaiseStatusChanged();
    }

    /// <summary>De onde vêm os scripts, para o log do início.</summary>
    public string DescribeMode()
    {
        if (_precompiled is null)
        {
            return "modo fontes: compila os .cs da pasta de scripts e recarrega ao salvar";
        }

        var ignored = ScriptSources.Any(_root) ? "; há .cs na pasta, que ficam ignorados (apague a DLL para voltar a compilá-los)" : string.Empty;
        return $"modo DLL pronta: roda {_precompiled}, sem compilar nem observar .cs{ignored}";
    }

    // Fora de linha: quem chama não pode levar o JIT a carregar o Roslyn, que falta num host exportado sem ele.
    [MethodImpl(MethodImplOptions.NoInlining)]
    private CompileResult CompileSources(IReadOnlyList<SourceFile> files)
    {
        try
        {
            return Compiler().Compile(files);
        }
        catch (FileNotFoundException ex) when (ex.FileName?.StartsWith("Microsoft.CodeAnalysis", StringComparison.Ordinal) == true)
        {
            return new CompileResult
            {
                AssemblyName = string.Empty,
                Diagnostics = [new ScriptDiagnostic("error", "EVS0009", $"este host não traz o compilador: a pasta de scripts precisa de {PrecompiledScripts.FileName}", string.Empty, 0, 0)],
                Duration = TimeSpan.Zero,
            };
        }
    }

    [MethodImpl(MethodImplOptions.NoInlining)]
    private ScriptCompiler Compiler()
    {
        lock (_compilerLock)
        {
            return _compiler ??= new ScriptCompiler(_root);
        }
    }

    [MethodImpl(MethodImplOptions.NoInlining)]
    private LoadedVersion? Load(CompileResult result, int number, out List<ScriptDiagnostic> errors)
    {
        errors = [];
        var context = new AssemblyLoadContext($"evengia-scripts/v{number}", isCollectible: true);
        var instances = new List<ScriptInstance>(result.Scripts.Count);
        try
        {
            Assembly assembly;
            using (var pe = new MemoryStream(result.PeImage!, writable: false))
            using (var pdb = result.PdbImage is null ? null : new MemoryStream(result.PdbImage, writable: false))
            {
                assembly = context.LoadFromStream(pe, pdb);
            }

            var scripts = _precompiled is null ? result.Scripts : PrecompiledScripts.Find(assembly, result.PeImage!, errors);
            foreach (var info in scripts)
            {
                var type = assembly.GetType(info.TypeName, throwOnError: false);
                if (type is null)
                {
                    errors.Add(new ScriptDiagnostic("error", "EVS0005", $"tipo '{info.TypeName}' não encontrado no assembly compilado", info.File, info.Line, info.Column));
                    continue;
                }

                try
                {
                    instances.Add(new ScriptInstance(info, (IGameScript)Activator.CreateInstance(type)!));
                }
                catch (Exception ex) when (ex is TargetInvocationException or MemberAccessException or InvalidCastException)
                {
                    var inner = ExceptionLocator.Unwrap(ex);
                    var frame = ExceptionLocator.Find(inner, _root);
                    errors.Add(new ScriptDiagnostic(
                        "error",
                        "EVS0006",
                        $"o construtor do script '{info.Name}' lançou {inner.GetType().Name}: {inner.Message}",
                        frame?.File ?? info.File,
                        frame?.Line ?? info.Line,
                        frame?.Column ?? info.Column));
                }
            }
        }
        catch (Exception ex) when (ex is BadImageFormatException or TypeLoadException or ReflectionTypeLoadException or IOException)
        {
            errors.Add(new ScriptDiagnostic("error", "EVS0007", $"falha ao carregar o assembly dos scripts: {ex.Message}", string.Empty, 0, 0));
        }

        if (errors.Count == 0)
        {
            Prepare(instances);
            return new LoadedVersion(number, context, instances);
        }

        instances.Clear();
        context.Unload();
        return null;
    }

    /// <summary>
    /// Compila um script mínimo em segundo plano depois da carga inicial: o JIT do Roslyn esquenta e a primeira
    /// recarga a quente não paga esse custo.
    /// </summary>
    public void WarmUpInBackground()
    {
        if (_precompiled is null)
        {
            _ = Task.Run(WarmUp);
        }
    }

    [MethodImpl(MethodImplOptions.NoInlining)]
    private void WarmUp()
    {
        var sw = Stopwatch.StartNew();
        Compiler().WarmUp();
        _log.Debug(string.Create(CultureInfo.InvariantCulture, $"compilador aquecido em {sw.ElapsedMilliseconds} ms"));
    }

    // ------------------------------------------------------------------ fila de trabalho

    /// <summary>Começa a rodar os scripts (host conectado ao núcleo): <c>OnStart</c>.</summary>
    public void Start() => TryPost(new StartItem());

    /// <summary>Para os scripts (desconexão ou fim): <c>OnStop</c>.</summary>
    public void Stop(string reason) => TryPost(new StopItem(reason));

    /// <summary>Entrega um evento do núcleo aos scripts (na ordem de chegada).</summary>
    public void Post(GameEvent e)
    {
        if (e.IsTick)
        {
            lock (_droppedLock)
            {
                if (_queuedTicks >= MaxQueuedTicks)
                {
                    _droppedDt += e.Dt;
                    _droppedTicks++;
                    if (!_warnedBacklog)
                    {
                        _warnedBacklog = true;
                        _log.Warn($"os scripts estão mais lentos que a simulação ({_queuedTicks} ticks na fila): ticks atrasados serão fundidos (o dt se acumula)");
                    }

                    return;
                }

                _queuedTicks++;
            }
        }

        TryPost(new EventItem(e));
    }

    /// <summary>
    /// Para de entregar eventos e ticks (os que estão na fila são descartados); início, parada e troca de versão
    /// continuam. Usado no fim do host e no <c>--once</c>, logo depois do primeiro tick.
    /// </summary>
    public void SuppressEvents() => _suppressEvents = true;

    private bool TryPost(WorkItem item)
    {
        try
        {
            _queue.Add(item);
            _wake?.Invoke();
            return true;
        }
        catch (InvalidOperationException)
        {
            // Fila fechada: host encerrando.
            if (item is SwapItem swap)
            {
                swap.Done.TrySetResult();
            }

            return false;
        }
    }

    private void DrainQueue()
    {
        while (_queue.TryTake(out var item))
        {
            Process(item);
        }
    }

    private void DispatchLoop()
    {
        try
        {
            foreach (var item in _queue.GetConsumingEnumerable())
            {
                Process(item);
            }
        }
        catch (ObjectDisposedException)
        {
            // Um script travado só voltou depois do fim do host: não há mais nada a despachar.
        }
    }

    [MethodImpl(MethodImplOptions.NoInlining)]
    private void Process(WorkItem item)
    {
        try
        {
            switch (item)
            {
                case EventItem { Event: var e }:
                    DispatchEvent(e);
                    break;
                case StartItem:
                    DoStart();
                    break;
                case StopItem { Reason: var reason }:
                    DoStop(reason);
                    break;
                case SwapItem swap:
                    try
                    {
                        DoSwap(swap.Version);
                    }
                    finally
                    {
                        swap.Done.TrySetResult();
                    }

                    break;
            }
        }
        catch (Exception ex)
        {
            // Erros de script já são tratados em Invoke; isto seria um erro do próprio host.
            _log.Error($"erro interno no despacho: {ex}");
        }
    }

    [MethodImpl(MethodImplOptions.NoInlining)]
    private void DispatchEvent(GameEvent e)
    {
        var dt = e.Dt;
        if (e.IsTick && _wake is null)
        {
            lock (_droppedLock)
            {
                _queuedTicks--;
                if (_droppedTicks > 0)
                {
                    dt += _droppedDt;
                    _droppedDt = 0;
                    _droppedTicks = 0;
                }

                if (_queuedTicks == 0)
                {
                    _warnedBacklog = false;
                }
            }
        }

        if (_suppressEvents)
        {
            return;
        }

        if (_running && _current is { } version)
        {
            foreach (var instance in version.Instances)
            {
                if (instance.Disabled || instance.Context is not { } ctx)
                {
                    continue;
                }

                DeliverFiles(instance);
                ctx.Step = e.Step;
                ctx.Time = e.Time;
                if (e.IsTick)
                {
                    ctx.Ticks++;
                    Invoke(instance, Callback.Tick, e, dt);
                }
                else
                {
                    Invoke(instance, Callback.Event, e, 0f);
                }
            }
        }

        try
        {
            Dispatched?.Invoke(e);
        }
        catch (Exception ex)
        {
            _log.Error($"erro num observador de eventos do host: {ex.Message}");
        }
    }

    private void DoStart()
    {
        if (_running)
        {
            return;
        }

        _running = true;
        if (_current is { } version)
        {
            StartVersion(version);
        }
    }

    private void DoStop(string reason)
    {
        if (!_running)
        {
            return;
        }

        if (_current is { } version)
        {
            StopVersion(version, reason);
        }

        _running = false;
    }

    [MethodImpl(MethodImplOptions.NoInlining)]
    private void DoSwap(LoadedVersion next)
    {
        var old = _current;
        InheritPending(old, next);
        if (old is not null && _running)
        {
            StopVersion(old, $"recarga para v{next.Number}");
        }

        _current = next;
        if (_running)
        {
            StartVersion(next);
        }

        if (old is not null)
        {
            Unload(old);
        }
    }

    private void StartVersion(LoadedVersion version)
    {
        foreach (var instance in version.Instances)
        {
            instance.Stopping?.Dispose();
            instance.Stopping = new CancellationTokenSource();
            instance.Context = new ScriptContext(_engine, instance.Info.Name, _log, instance.Stopping.Token);
            Array.Clear(instance.FailStreak);
            Invoke(instance, Callback.Start, null, 0f);
        }
    }

    private void StopVersion(LoadedVersion version, string reason)
    {
        _log.Debug($"parando v{version.Number} ({reason})");
        foreach (var instance in version.Instances)
        {
            if (instance.Context is null)
            {
                continue;
            }

            try
            {
                instance.Stopping?.Cancel();
            }
            catch (AggregateException ex)
            {
                _log.Error($"[{instance.Info.Name}] erro num cancelamento registrado pelo script: {ex.InnerException?.Message}");
            }

            Invoke(instance, Callback.Stop, null, 0f);
            instance.Context = null;
        }
    }

    [MethodImpl(MethodImplOptions.NoInlining)]
    private void Unload(LoadedVersion old)
    {
        var number = old.Number;
        var weak = old.Release();
        if (weak is not null)
        {
            _ = ConfirmUnloadAsync(weak, number);
        }
    }

    /// <summary>Confirma com o GC que o contexto da versão antiga saiu da memória.</summary>
    private async Task ConfirmUnloadAsync(WeakReference weak, int number)
    {
        var sw = Stopwatch.StartNew();
        for (var i = 0; i < 60; i++)
        {
            if (_wake is null)
            {
                GC.Collect();
                GC.WaitForPendingFinalizers();
                GC.Collect();
            }
            else
            {
                // Dentro do jogo a coleta corre em segundo plano, sem parar o passo.
                GC.Collect(GC.MaxGeneration, GCCollectionMode.Forced, blocking: false);
            }

            if (!weak.IsAlive)
            {
                _log.Info(string.Create(CultureInfo.InvariantCulture, $"v{number} descarregada da memória (GC confirmou em {sw.ElapsedMilliseconds} ms)"));
                return;
            }

            try
            {
                await Task.Delay(_wake is null ? 100 : 500, _lifetimeToken).ConfigureAwait(false);
            }
            catch (OperationCanceledException)
            {
                return;
            }
        }

        _log.Warn($"v{number} ainda está na memória depois de {sw.Elapsed.TotalSeconds:0} s: algum objeto de fora segura tipos do script " +
                  "(evento estático, timer, tarefa pendente, cache); solte em OnStop o que pegou em OnStart");
    }

    // ------------------------------------------------------------------ chamadas aos scripts

    /// <summary>Entrega ao script os arquivos que terminaram de ser lidos.</summary>
    private void DeliverFiles(ScriptInstance instance)
    {
        while (!instance.Disabled && instance.Context is { } ctx && ctx.Files.TryTake(out var ready))
        {
            Invoke(instance, Callback.File, null, 0f, ready);
        }
    }

    private enum Callback
    {
        Start = 0,
        Tick = 1,
        Event = 2,
        Stop = 3,
        File = 4,
    }

    private void Invoke(ScriptInstance instance, Callback callback, GameEvent? e, float dt, Action? ready = null)
    {
        var ctx = instance.Context!;
        var method = callback switch
        {
            Callback.Start => "OnStart",
            Callback.Tick => "OnTick",
            Callback.Event => "OnEvent",
            Callback.File => "Files",
            _ => "OnStop",
        };
        Volatile.Write(ref _callName, $"{instance.Info.Name}.{method}");
        Interlocked.Exchange(ref _callWarned, 0);
        Interlocked.Exchange(ref _callStart, Stopwatch.GetTimestamp());
        var strict = callback is Callback.Tick or Callback.Event or Callback.File && instance.Strict[(int)callback] > 0;
        _guard.Begin(strict ? _options.CallLimit : _options.LoadLimit);
        try
        {
            switch (callback)
            {
                case Callback.Start:
                    instance.Script.OnStart(ctx);
                    break;
                case Callback.Tick:
                    instance.Script.OnTick(ctx, dt);
                    break;
                case Callback.Event:
                    instance.Script.OnEvent(ctx, e!);
                    break;
                case Callback.File:
                    ready!();
                    break;
                default:
                    instance.Script.OnStop(ctx);
                    break;
            }

            ref var streak = ref instance.FailStreak[(int)callback];
            if (streak > 3)
            {
                _log.Info($"[{instance.Info.Name}] {method} voltou a funcionar depois de {streak} falhas seguidas");
            }

            streak = 0;
            instance.Timeouts[(int)callback] = 0;
            if (callback is Callback.Tick)
            {
                ctx.LostTime = 0;
            }
        }
        catch (Exception ex)
        {
            _guard.End();
            var cut = string.Empty;
            if (ex is ScriptTimeoutException && callback is Callback.Tick)
            {
                // Não volta ao tick seguinte: um passo enorme quebraria o script que já estava com dificuldade.
                ctx.LostTime += dt;
                cut = string.Create(
                    CultureInfo.InvariantCulture,
                    $"; {dt * 1000.0:0.0} ms de tempo simulado perdidos com este tick ({ctx.LostTime * 1000.0:0.0} ms desde o último completo, em ctx.LostTime)");
            }

            ReportScriptException(instance, callback, method, ex, cut);
            if (ex is ScriptTimeoutException && ++instance.Timeouts[(int)callback] >= MaxTimeouts)
            {
                Disable(instance, method);
            }
        }
        finally
        {
            _guard.End();
            var took = Stopwatch.GetElapsedTime(Interlocked.Exchange(ref _callStart, 0));
            ref var left = ref instance.Strict[(int)callback];
            left = took >= _options.CallLimit ? StrictCalls : Math.Max(0, left - 1);
            if (callback is Callback.Tick)
            {
                WatchCost(instance, took);
            }
        }
    }

    /// <summary>O passo espera pelos scripts: avisa, com o nome, quando um deles pesa de forma repetida.</summary>
    private void WatchCost(ScriptInstance instance, TimeSpan took)
    {
        if (instance.WindowTicks++ == 0)
        {
            instance.WindowStart = Stopwatch.GetTimestamp();
        }

        if (took >= HeavyTick)
        {
            instance.HeavyTicks++;
            instance.WorstTick = took > instance.WorstTick ? took : instance.WorstTick;
        }

        // quem roda de N em N passos demora a somar ticks: a conta também fecha por tempo
        if (instance.WindowTicks < HeavyWindow && (instance.WindowTicks < 5 || Stopwatch.GetElapsedTime(instance.WindowStart) < HeavyRepeat))
        {
            return;
        }

        var heavy = instance.HeavyTicks * 10 >= instance.WindowTicks;
        ShowHeavy(instance.Info.Name, heavy ? instance.WorstTick : null);
        if (heavy && Stopwatch.GetElapsedTime(instance.WarnedHeavy) >= HeavyRepeat)
        {
            instance.WarnedHeavy = Stopwatch.GetTimestamp();
            _log.Warn(string.Create(
                CultureInfo.InvariantCulture,
                $"o script '{instance.Info.Name}' passou de {HeavyTick.TotalMilliseconds:0} ms em {instance.HeavyTicks} dos últimos {instance.WindowTicks} ticks (o pior, {instance.WorstTick.TotalMilliseconds:0.0} ms): o passo da simulação espera por ele"));
        }

        instance.WindowTicks = 0;
        instance.HeavyTicks = 0;
        instance.WorstTick = TimeSpan.Zero;
    }

    /// <summary>Põe ou tira o script da lista de pesados e conta à engine quando ela muda.</summary>
    private void ShowHeavy(string name, TimeSpan? worst)
    {
        lock (_statusLock)
        {
            if (worst is { } w)
            {
                _heavy[name] = w;
            }
            else if (!_heavy.Remove(name))
            {
                return;
            }
        }

        RaiseStatusChanged();
    }

    private void ReportScriptException(ScriptInstance instance, Callback callback, string method, Exception ex, string cut)
    {
        ref var streak = ref instance.FailStreak[(int)callback];
        streak++;
        if (streak > 3 && streak % 100 != 0)
        {
            return;
        }

        var description = ExceptionLocator.Describe(ex, _root, instance.Info.Location);
        var repeat = streak switch
        {
            3 => " (as próximas repetições serão resumidas)",
            > 3 => $" (repetiu {streak} vezes seguidas)",
            _ => string.Empty,
        };
        _log.Error($"[{instance.Info.Name}] exceção em {method}: {description}{cut}{repeat}");
    }

    /// <summary>O script estoura o tempo toda vez: para de ser chamado até a próxima recarga.</summary>
    private void Disable(ScriptInstance instance, string method)
    {
        instance.Disabled = true;
        var info = instance.Info;
        var diagnostic = new ScriptDiagnostic(
            "error",
            "EVS0021",
            $"o script '{info.Name}' foi desligado: {method} passou de {_options.CallLimit.TotalMilliseconds:0} ms {MaxTimeouts} vezes seguidas; corrija e salve para religar",
            info.File,
            info.Line,
            info.Column);
        _log.Error(diagnostic.ToString());
        lock (_statusLock)
        {
            _state = "error";
            _diagnostics = [.. _diagnostics, diagnostic];
            _heavy.Remove(info.Name);
        }

        RaiseStatusChanged();
    }

    /// <summary>Descreve uma exceção que escapou de uma tarefa ou thread do script.</summary>
    public string Describe(Exception ex) => ExceptionLocator.Describe(ex, _root, "script");

    private void CheckSlowCall(object? state)
    {
        var start = Interlocked.Read(ref _callStart);
        if (start == 0)
        {
            return;
        }

        var elapsed = Stopwatch.GetElapsedTime(start);
        if (elapsed >= SlowCallWarning && Interlocked.Exchange(ref _callWarned, 1) == 0)
        {
            _log.Warn(string.Create(
                CultureInfo.InvariantCulture,
                $"{Volatile.Read(ref _callName)} está há {elapsed.TotalSeconds:0.0} s sem retornar; os próximos ticks e eventos esperam (laço infinito? chamada síncrona lenta?)"));
        }
    }

    // ------------------------------------------------------------------ watcher

    /// <summary>Observa a pasta de scripts e recarrega ao salvar (nada a observar com a DLL pronta).</summary>
    public void StartWatching()
    {
        if (_precompiled is not null)
        {
            return;
        }

        try
        {
            var watcher = new FileSystemWatcher(_root)
            {
                IncludeSubdirectories = true,
                NotifyFilter = NotifyFilters.FileName | NotifyFilters.DirectoryName | NotifyFilters.LastWrite
                               | NotifyFilters.Size | NotifyFilters.CreationTime,
                InternalBufferSize = 64 * 1024,
            };
            watcher.Changed += OnFileEvent;
            watcher.Created += OnFileEvent;
            watcher.Deleted += OnFileEvent;
            watcher.Renamed += OnFileRenamed;
            watcher.Error += OnWatcherError;
            watcher.EnableRaisingEvents = true;
            _watcher = watcher;
            _log.Debug($"observando {_root} (debounce {_options.Debounce.TotalMilliseconds:0} ms)");
        }
        catch (Exception ex) when (ex is IOException or ArgumentException or PlatformNotSupportedException)
        {
            _log.Warn($"não foi possível observar {_root} ({ex.Message}); recarga a quente desativada (use o comando 'recarregar')");
        }
    }

    private void StopWatching()
    {
        var watcher = Interlocked.Exchange(ref _watcher, null);
        if (watcher is null)
        {
            return;
        }

        watcher.EnableRaisingEvents = false;
        watcher.Changed -= OnFileEvent;
        watcher.Created -= OnFileEvent;
        watcher.Deleted -= OnFileEvent;
        watcher.Renamed -= OnFileRenamed;
        watcher.Error -= OnWatcherError;
        watcher.Dispose();
        lock (_pendingLock)
        {
            _pendingChange?.Cancel();
            _pendingChange = null;
        }
    }

    private void OnFileEvent(object sender, FileSystemEventArgs e)
    {
        if (Relevant(e.FullPath))
        {
            ScheduleReload();
        }
    }

    private void OnFileRenamed(object sender, RenamedEventArgs e)
    {
        if (Relevant(e.OldFullPath) || Relevant(e.FullPath))
        {
            ScheduleReload();
        }
    }

    private void OnWatcherError(object sender, ErrorEventArgs e)
    {
        _log.Warn($"o observador de arquivos perdeu eventos ({e.GetException().Message}); recompilando tudo");
        ScheduleReload();
    }

    private bool Relevant(string fullPath)
    {
        string relative;
        try
        {
            relative = ScriptSources.Relative(_root, fullPath);
        }
        catch (ArgumentException)
        {
            return false;
        }

        if (relative.EndsWith(".cs", StringComparison.OrdinalIgnoreCase))
        {
            return ScriptSources.IsScriptPath(relative);
        }

        // Pasta criada, apagada ou renomeada (pode levar .cs junto); arquivos de outros tipos não interessam.
        return !Path.HasExtension(relative) && ScriptSources.IsScriptPath(relative + "/_.cs");
    }

    private void ScheduleReload()
    {
        if (Volatile.Read(ref _stopped) != 0)
        {
            return;
        }

        CancellationTokenSource change;
        long first;
        lock (_pendingLock)
        {
            if (_pendingChange is { } previous)
            {
                previous.Cancel();
                first = _pendingFirst;
            }
            else
            {
                first = Stopwatch.GetTimestamp();
                _pendingFirst = first;
            }

            change = new CancellationTokenSource();
            _pendingChange = change;
        }

        _ = DebounceAsync(change, first);
    }

    private async Task DebounceAsync(CancellationTokenSource change, long first)
    {
        try
        {
            await Task.Delay(_options.Debounce, change.Token).ConfigureAwait(false);
        }
        catch (OperationCanceledException)
        {
            return;
        }

        lock (_pendingLock)
        {
            if (!ReferenceEquals(_pendingChange, change))
            {
                return;
            }

            _pendingChange = null;
        }

        try
        {
            await ReloadAsync(first, "salvamento").ConfigureAwait(false);
        }
        catch (Exception ex)
        {
            _log.Error($"falha ao recarregar: {ex}");
        }
    }

    // ------------------------------------------------------------------ estado

    /// <summary>Estado no formato do contrato (<c>Scripts.ReportStatus</c>).</summary>
    public Proto.ScriptStatus BuildStatus()
    {
        lock (_statusLock)
        {
            var status = new Proto.ScriptStatus
            {
                Host = HostName,
                State = _state,
                LastReloadMs = _lastReloadMs,
                ReloadCount = _reloadCount,
            };
            status.Scripts.AddRange(_scriptNames);
            status.Heavy.AddRange(_heavy
                .Where(h => _scriptNames.Contains(h.Key))
                .Select(h => new Proto.HeavyScript { Name = h.Key, WorstUs = (uint)h.Value.TotalMicroseconds }));
            status.Diagnostics.AddRange(_diagnostics.Select(d => new Proto.Diagnostic
            {
                File = d.File,
                Line = (uint)Math.Max(0, d.Line),
                Column = (uint)Math.Max(0, d.Column),
                Severity = d.Severity,
                Code = d.Code,
                Message = d.Message,
            }));
            return status;
        }
    }

    /// <summary>Resumo do estado para o comando <c>estado</c> do console.</summary>
    public string DescribeStatus(bool connected)
    {
        lock (_statusLock)
        {
            var scripts = _scriptNames.Count == 0 ? "nenhum" : string.Join(", ", _scriptNames);
            return string.Create(
                CultureInfo.InvariantCulture,
                $"estado {_state}; scripts: {scripts}; recargas: {_reloadCount}; última carga: {_lastReloadMs} ms; " +
                $"diagnósticos: {_diagnostics.Count}; núcleo: {(connected ? "conectado" : "desconectado")}");
        }
    }

    private void RaiseStatusChanged()
    {
        try
        {
            StatusChanged?.Invoke();
        }
        catch (Exception ex)
        {
            _log.Error($"erro ao avisar mudança de estado: {ex.Message}");
        }
    }

    // ------------------------------------------------------------------ fim

    /// <summary>Para de observar, chama <c>OnStop</c> (se rodando), esvazia a fila e descarrega a versão atual.</summary>
    public async Task ShutdownAsync()
    {
        if (Interlocked.Exchange(ref _stopped, 1) != 0)
        {
            return;
        }

        StopWatching();
        _suppressEvents = true;
        _lifetime.Cancel();
        TryPost(new StopItem("host encerrando"));
        _queue.CompleteAdding();
        await Task.Run(() => _dispatcher?.Join(TimeSpan.FromSeconds(10))).ConfigureAwait(false);
        if (_dispatcher is { IsAlive: true })
        {
            _log.Warn("a thread dos scripts não terminou em 10 s (um script travado?); saindo assim mesmo");
            return;
        }

        var last = _current;
        _current = null;
        if (last is not null)
        {
            last.Release();
        }
    }

    /// <summary>Dentro do processo: o mesmo que <see cref="ShutdownAsync"/>, na thread do ponto fixo.</summary>
    public void ShutdownNow()
    {
        if (Interlocked.Exchange(ref _stopped, 1) != 0)
        {
            return;
        }

        StopWatching();
        _suppressEvents = true;
        _lifetime.Cancel();
        DrainQueue();
        DoStop("a engine fechou os scripts");
        _queue.CompleteAdding();
        var last = _current;
        _current = null;
        last?.Release();
    }

    public void Dispose()
    {
        _watchdog.Dispose();
        _guard.Dispose();
        StopWatching();
        _lifetime.Cancel();
        _queue.CompleteAdding();
        if (_dispatcher is { IsAlive: false })
        {
            _queue.Dispose();
        }

        _reloadGate.Dispose();
        _lifetime.Dispose();
    }

    private abstract record WorkItem;

    private sealed record EventItem(GameEvent Event) : WorkItem;

    private sealed record StartItem : WorkItem;

    private sealed record StopItem(string Reason) : WorkItem;

    private sealed record SwapItem(LoadedVersion Version, TaskCompletionSource Done) : WorkItem;
}
