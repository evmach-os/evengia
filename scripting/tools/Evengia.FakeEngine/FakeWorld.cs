using System.Diagnostics;
using System.Globalization;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using System.Threading.Channels;
using Evengia.Protocol.V1;
using Google.Protobuf;
using Grpc.Core;
using static Evengia.FakeEngine.FakeValues;

namespace Evengia.FakeEngine;

/// <summary>
/// O mundo em memória da FakeEngine: simulação que avança em passos fixos, entidades, câmeras, variáveis, objetivos,
/// regras declaradas na cena, histórico com desfazer, snapshots, replays, log, eventos e o estado do host de scripts. A
/// jogabilidade (entrada, combate, itens, física, corrida...) está em <c>FakeGameplay.cs</c>.
/// Tudo sob um único lock. Erros viram <see cref="RpcException"/> com os status do contrato.
/// </summary>
internal sealed partial class FakeWorld : IConditionWorld, IDisposable
{
    public const string EngineVersion = "fake-0.1.0";
    public const uint ApiVersion = 1;

    private const int MaxLogLines = 2000;
    private const int MaxRecords = 5000;
    private const int DemoParticles = 125;

    private static readonly string[] s_bones = ["pelve", "tronco", "cabeca", "braco_e", "braco_d", "perna_e", "perna_d"];
    private static readonly string[] s_muscles = ["biceps_e", "biceps_d", "quadriceps_e", "quadriceps_d", "panturrilha_e", "panturrilha_d"];
    private static readonly string[] s_materials = ["terra", "agua", "madeira", "pedra", "areia"];
    private static readonly string[] s_levels = ["trace", "debug", "info", "warn", "error"];
    private static readonly string[] s_debugViews = ["", "temperature", "moisture", "tension", "wind", "lod"];

    private readonly object _gate = new();
    private readonly FakeEngineOptions _options;
    private readonly Action<string> _output;
    private readonly double _dt;
    private readonly ConditionEvaluator _evaluator;
    private readonly CancellationTokenSource _stopping = new();

    private readonly SortedDictionary<string, Entity> _entities = new(StringComparer.Ordinal);
    private readonly SortedDictionary<string, Value> _vars = new(StringComparer.Ordinal);
    private readonly SortedDictionary<string, Camera> _cameras = new(StringComparer.Ordinal);
    private readonly Dictionary<string, float[]> _muscles = new(StringComparer.Ordinal);
    private readonly List<Objective> _objectives = [];
    private readonly List<SceneRule> _rules = [];
    private readonly List<HistoryItem> _history = [];
    private readonly Dictionary<string, (SnapshotInfo Info, WorldState State)> _snapshots = new(StringComparer.Ordinal);
    private readonly Dictionary<string, ReplayInfo> _replays = new(StringComparer.Ordinal);
    private readonly List<Subscriber> _subscribers = [];
    private readonly List<FakeLogLine> _logs = [];
    private readonly List<FakeAppliedOp> _ops = [];
    private readonly List<FakeAction> _actions = [];
    private readonly List<FakeEvent> _events = [];

    private bool _playing;
    private ulong _step;
    private double _time;
    private float _speed = 1f;
    private double _worldYears;
    private float _hour = 8f;
    private float _day = 120f;
    private string _scene = "cenas/demo.scene.ron";
    private string _outcome = "playing";
    private bool _playerInTrigger;
    private (string Path, ulong StartStep)? _recording;
    private FakeScriptStatus? _scriptStatus;
    private long _statusSequence;
    private string? _sharedDir;
    private Task? _loop;

    public FakeWorld(FakeEngineOptions options)
    {
        _options = options;
        _output = options.Output ?? (line => Console.Out.WriteLine(line));
        _dt = 1.0 / Math.Clamp(options.StepHz, 1, 1000);
        _evaluator = new ConditionEvaluator(this);
        lock (_gate)
        {
            ResetWorld();
            _playing = options.AutoPlay;
        }
    }

    /// <summary>Disparado (fora do lock) quando chega um relatório do host de scripts ou muda uma variável.</summary>
    public event Action? Changed;

    public double Time
    {
        get
        {
            lock (_gate)
            {
                return _time;
            }
        }
    }

    public ulong Step
    {
        get
        {
            lock (_gate)
            {
                return _step;
            }
        }
    }

    public bool Playing
    {
        get
        {
            lock (_gate)
            {
                return _playing;
            }
        }
    }

    public int SubscriberCount
    {
        get
        {
            lock (_gate)
            {
                return _subscribers.Count;
            }
        }
    }

    public void Start() => _loop = Task.Run(() => RunLoopAsync(_stopping.Token));

    // ================================================================== laço da simulação

    private async Task RunLoopAsync(CancellationToken ct)
    {
        using var timer = new PeriodicTimer(TimeSpan.FromMilliseconds(4));
        var last = Stopwatch.GetTimestamp();
        var accumulator = 0.0;
        try
        {
            while (await timer.WaitForNextTickAsync(ct).ConfigureAwait(false))
            {
                var now = Stopwatch.GetTimestamp();
                var real = Stopwatch.GetElapsedTime(last, now).TotalSeconds;
                last = now;
                lock (_gate)
                {
                    if (!_playing)
                    {
                        accumulator = 0;
                        continue;
                    }

                    accumulator += real * _speed;
                    var steps = 0;
                    while (accumulator >= _dt && steps < 20)
                    {
                        StepOnce();
                        accumulator -= _dt;
                        steps++;
                    }

                    if (steps == 20)
                    {
                        accumulator = 0;
                    }
                }
            }
        }
        catch (OperationCanceledException)
        {
        }
    }

    /// <summary>Um passo (sob o lock).</summary>
    private void StepOnce()
    {
        _step++;
        _time = _step * _dt;
        _hour = (float)((_hour + (_dt / 60.0)) % 24.0);
        BeginGameplayStep();
        if (_options.DemoWorld)
        {
            UpdateDemoWorld();
        }

        StepGameplay();
        EvaluateRules();
        UpdateObjectives();
        foreach (var sub in _subscribers)
        {
            if (sub.TickEvery > 0 && _step % sub.TickEvery == 0)
            {
                var dt = (float)(_time - sub.LastTickTime);
                sub.LastTickTime = _time;
                sub.Channel.Writer.TryWrite(new GameEvent { Type = "tick", Step = _step, TimeS = _time, Dt = dt });
            }
        }
    }

    private void UpdateDemoWorld()
    {
        if (!_entities.TryGetValue("jogador", out var player))
        {
            return;
        }

        player.Transform.Translation.X = (float)(7 * Math.Sin(0.4 * _time));
        if (_entities.TryGetValue("gatilho_npc", out var trigger))
        {
            var radius = trigger.Props.TryGetValue("raio", out var r) ? AsNumber(r) ?? 1.5 : 1.5;
            var inside = Distance(player, trigger) <= radius;
            if (inside != _playerInTrigger)
            {
                _playerInTrigger = inside;
                Emit(inside ? "trigger.enter" : "trigger.exit", "jogador", "gatilho_npc", null);
            }
        }

        if (_entities.TryGetValue("chave1", out var key) && Distance(player, key) < 0.75)
        {
            _entities.Remove("chave1");
            var keys = (long)(_vars.TryGetValue("chaves", out var k) ? AsNumber(k) ?? 0 : 0) + 1;
            _vars["chaves"] = new Value { IntValue = keys };
            ChangeItem("jogador", "chave", 1);
            Emit("item.coletado", "jogador", "chave1", new Dictionary<string, Value> { ["item"] = Of("chave") });
            Log("info", "mundo", $"o jogador pegou a chave (chaves = {keys})");
        }
    }

    private void EvaluateRules()
    {
        foreach (var rule in _rules.ToList())
        {
            if (rule.Once && rule.Fired)
            {
                continue;
            }

            var now = _evaluator.Evaluate(rule.When, out var error);
            if (error is not null)
            {
                if (!rule.Broken)
                {
                    rule.Broken = true;
                    Log("warn", "regras", $"regra \"{rule.Id}\": {error}");
                }

                continue;
            }

            rule.Broken = false;
            if (now && !rule.LastValue)
            {
                rule.Fired = true;
                Log("info", "regras", $"regra \"{rule.Id}\" disparou ({rule.When})");
                foreach (var op in rule.Then)
                {
                    try
                    {
                        if (IsEffect(Variant(op).Variant))
                        {
                            RunEffect(op, new EffectContext(string.Empty, string.Empty));
                        }
                        else
                        {
                            Interpret(op, "rule", out _);
                        }
                    }
                    catch (RpcException ex)
                    {
                        Log("warn", "regras", $"regra \"{rule.Id}\": {ex.Status.Detail}");
                    }
                    catch (Exception ex) when (ex is InvalidOperationException or FormatException)
                    {
                        Log("warn", "regras", $"regra \"{rule.Id}\": campo com o tipo errado: {ex.Message}");
                    }
                }
            }

            rule.LastValue = now;
        }
    }

    private void UpdateObjectives()
    {
        var keys = _vars.TryGetValue("chaves", out var k) ? AsNumber(k) ?? 0 : 0;
        if (keys >= 1)
        {
            SetObjective("pegar_chave", "done");
        }

        if (ObjectiveStatusCore("pegar_chave") == "done" && ObjectiveStatusCore("abrir_porta") == "locked")
        {
            SetObjective("abrir_porta", "active");
        }

        var doorOpen = (_vars.TryGetValue("porta_aberta", out var open) && IsTruthy(open))
                       || (_entities.TryGetValue("porta1", out var door) && door.Props.TryGetValue("aberta", out var prop) && IsTruthy(prop));
        if (doorOpen && ObjectiveStatusCore("abrir_porta") == "active")
        {
            SetObjective("abrir_porta", "done");
        }

        if (_vars.TryGetValue("npc_saudou", out var greeted) && IsTruthy(greeted))
        {
            SetObjective("falar_npc", "done");
        }

        if (_outcome == "playing" && _objectives.Count > 0 && _objectives.Where(o => !o.Optional).All(o => o.Status == "done"))
        {
            _outcome = "won";
            Emit("game.won", string.Empty, string.Empty, null);
            Log("info", "jogo", "todos os objetivos obrigatórios concluídos: vitória");
        }
    }

    private void SetObjective(string id, string status)
    {
        var objective = _objectives.FirstOrDefault(o => o.Id == id);
        if (objective is null || objective.Status == status)
        {
            return;
        }

        objective.Status = status;
        if (status == "done")
        {
            Emit("objective.done", string.Empty, id, new Dictionary<string, Value> { ["title"] = Of(objective.Title) });
            Log("info", "jogo", $"objetivo concluído: {objective.Title}");
        }
    }

    // ================================================================== eventos

    private void Emit(string type, string source, string target, IDictionary<string, Value>? data)
    {
        var e = new GameEvent { Type = type, Step = _step, TimeS = _time, Source = source, Target = target };
        if (data is not null)
        {
            e.Data.Add(data);
        }

        Record(_events, new FakeEvent(type, source, target, ToObjects(e.Data), _step, _time));
        foreach (var sub in _subscribers)
        {
            if (sub.Wants(type))
            {
                sub.Channel.Writer.TryWrite(e.Clone());
            }
        }
    }

    public Subscriber Subscribe(SubscribeRequest request)
    {
        lock (_gate)
        {
            var sub = new Subscriber(
                request.Types_.Where(t => !string.IsNullOrWhiteSpace(t)).ToArray(),
                request.TickEvery,
                string.IsNullOrWhiteSpace(request.Client) ? "cliente" : request.Client,
                _time);
            _subscribers.Add(sub);
            Log("info", "eventos", $"{sub.Client} assinou os eventos (tick a cada {sub.TickEvery} passo(s){(sub.Prefixes.Length == 0 ? string.Empty : $", tipos {string.Join(", ", sub.Prefixes)}")})");
            return sub;
        }
    }

    public void Unsubscribe(Subscriber sub)
    {
        lock (_gate)
        {
            if (_subscribers.Remove(sub))
            {
                sub.Channel.Writer.TryComplete();
                Log("info", "eventos", $"{sub.Client} saiu da assinatura de eventos");
            }
        }
    }

    // ================================================================== Engine

    public EngineInfo Info()
    {
        lock (_gate)
        {
            return InfoCore();
        }
    }

    private EngineInfo InfoCore()
    {
        var info = new EngineInfo
        {
            EngineVersion = EngineVersion,
            ApiVersion = ApiVersion,
            ProjectName = _options.ProjectName,
            ProjectDir = Environment.CurrentDirectory,
            Scene = _scene,
            Dim = "3d",
            Mode = "headless",
        };
        info.Capabilities.Add(["fake", "events", "scripts", "shared_memory"]);
        return info;
    }

    public void Log(LogRequest request)
    {
        var level = string.IsNullOrWhiteSpace(request.Level) ? "info" : request.Level.Trim().ToLowerInvariant();
        if (!s_levels.Contains(level))
        {
            throw Invalid($"nível de log desconhecido \"{request.Level}\" (use trace, debug, info, warn ou error)");
        }

        lock (_gate)
        {
            Log(level, string.IsNullOrWhiteSpace(request.Source) ? "cliente" : request.Source, request.Message);
        }
    }

    public LogLines GetLogs(GetLogsRequest request)
    {
        var min = string.IsNullOrWhiteSpace(request.MinLevel) ? 0 : Array.IndexOf(s_levels, request.MinLevel.Trim().ToLowerInvariant());
        if (min < 0)
        {
            throw Invalid($"nível mínimo desconhecido \"{request.MinLevel}\"");
        }

        var max = request.MaxLines == 0 ? 100 : (int)Math.Min(request.MaxLines, MaxLogLines);
        lock (_gate)
        {
            var lines = new LogLines();
            lines.Lines.Add(_logs.Where(l => Array.IndexOf(s_levels, l.Level) >= min).TakeLast(max).Select(l => l.ToString()));
            return lines;
        }
    }

    /// <summary>Registra e imprime (sob o lock).</summary>
    private void Log(string level, string source, string message)
    {
        var line = new FakeLogLine(DateTimeOffset.Now, level, source, message);
        _logs.Add(line);
        if (_logs.Count > MaxLogLines)
        {
            _logs.RemoveRange(0, _logs.Count - MaxLogLines);
        }

        if (level != "trace" && level != "debug")
        {
            _output($"{line.Time:HH:mm:ss.fff} [fake] {level,-5} [{source}] {message}");
        }
    }

    // ================================================================== Simulation

    public SimState State()
    {
        lock (_gate)
        {
            return StateCore();
        }
    }

    private SimState StateCore() => new()
    {
        Playing = _playing,
        Step = _step,
        TimeS = _time,
        Speed = _speed,
        Particles = ParticleCount,
        Constraints = 0,
        Bodies = (uint)_entities.Values.Count(HasBody),
        StateHash = StateHash(),
        WorldYears = _worldYears,
        HourOfDay = _hour,
        DayOfYear = _day,
    };

    public SimState Play()
    {
        lock (_gate)
        {
            if (!_playing)
            {
                _playing = true;
                Log("info", "simulação", "play");
            }

            return StateCore();
        }
    }

    public SimState Pause()
    {
        lock (_gate)
        {
            if (_playing)
            {
                _playing = false;
                Log("info", "simulação", "pausa");
            }

            return StateCore();
        }
    }

    public SimState Advance(uint steps)
    {
        if (steps > 1_000_000)
        {
            throw Invalid("no máximo 1.000.000 de passos por chamada");
        }

        lock (_gate)
        {
            for (var i = 0; i < Math.Max(1u, steps); i++)
            {
                StepOnce();
            }

            return StateCore();
        }
    }

    public SimState SetSpeed(float speed)
    {
        if (!(speed > 0) || speed > 100 || float.IsNaN(speed))
        {
            throw Invalid($"velocidade {speed.ToString(CultureInfo.InvariantCulture)} fora de (0, 100]");
        }

        lock (_gate)
        {
            _speed = speed;
            Log("info", "simulação", $"velocidade {speed.ToString("0.##", CultureInfo.InvariantCulture)}x");
            return StateCore();
        }
    }

    public SimState Rewind(uint steps)
    {
        lock (_gate)
        {
            var back = Math.Min(_step, steps);
            _step -= back;
            _time = _step * _dt;
            foreach (var sub in _subscribers)
            {
                sub.LastTickTime = _time;
            }

            Log("info", "simulação", $"voltou {back} passo(s)");
            return StateCore();
        }
    }

    public FastForwardReply FastForward(FastForwardRequest request)
    {
        if (!(request.Years >= 0) || request.Years > 1_000_000)
        {
            throw Invalid("anos fora de [0, 1.000.000]");
        }

        var sw = Stopwatch.StartNew();
        lock (_gate)
        {
            _worldYears += request.Years;
            _day = (float)((_day + (request.Years * 365.0)) % 365.0);
            var reply = new FastForwardReply { State = StateCore() };
            if (!string.IsNullOrWhiteSpace(request.SnapshotName))
            {
                reply.Snapshot = SaveSnapshotCore(request.SnapshotName.Trim()).Path;
            }

            Log("info", "eras", $"mundo avançou {request.Years.ToString("0.##", CultureInfo.InvariantCulture)} ano(s) (total {_worldYears.ToString("0.##", CultureInfo.InvariantCulture)})");
            reply.WallSeconds = sw.Elapsed.TotalSeconds;
            return reply;
        }
    }

    public SimMetrics Metrics()
    {
        lock (_gate)
        {
            var bodies = _entities.Values.Count(HasBody);
            return new SimMetrics
            {
                TotalMass = (bodies * BodyMass) + (ParticleCount * 0.5),
                KineticEnergy = 0.5 * 70.0 * Math.Pow(7 * 0.4 * Math.Cos(0.4 * _time), 2),
                PotentialEnergy = 0,
                ThermalEnergy = ParticleCount * 0.5 * 4186 * 20,
                StepMs = 0.05,
                Particles = ParticleCount,
                ActiveRegions = 1,
                ReducedRegions = 0,
                AggregatedRegions = 0,
            };
        }
    }

    public ParticleBatch ReadParticles(ReadParticlesRequest request)
    {
        if ((request.Min is null) != (request.Max is null))
        {
            throw Invalid("a caixa precisa de min e max (ou de nenhum)");
        }

        List<(uint Id, Vec3 Position, float Temperature, int Material)> particles;
        lock (_gate)
        {
            particles = ParticleSet();
        }

        var batch = new ParticleBatch();
        foreach (var (id, p, temperature, material) in particles)
        {
            if (request.Min is { } min && request.Max is { } max
                && (p.X < min.X || p.Y < min.Y || p.Z < min.Z || p.X > max.X || p.Y > max.Y || p.Z > max.Z))
            {
                continue;
            }

            batch.Ids.Add(id);
            batch.Positions.Add([p.X, p.Y, p.Z]);
            batch.Materials.Add(s_materials[material]);
            batch.Temperatures.Add(temperature);
            batch.Moistures.Add(material == 1 ? 1f : 0.1f);
            if (request.Limit > 0 && batch.Ids.Count >= request.Limit)
            {
                break;
            }
        }

        return batch;
    }

    /// <summary>Grava o quadro atual no arquivo de memória compartilhada (layout v1, convenção seqlock).</summary>
    public SharedMemoryInfo OpenSharedMemory()
    {
        ulong step;
        double time;
        List<(uint Id, Vec3 Position, float Temperature, int Material)> particles;
        lock (_gate)
        {
            step = _step;
            time = _time;
            particles = ParticleSet();
            _sharedDir ??= Path.Combine(Path.GetTempPath(), $"evengia-fake-{Environment.ProcessId}");
        }

        Directory.CreateDirectory(_sharedDir);
        var path = Path.Combine(_sharedDir, "particles.bin");
        var size = 64 + (16 * particles.Count) + (2 * particles.Count);
        var buffer = new byte[size];
        "EVSM"u8.CopyTo(buffer);
        BitConverter.TryWriteBytes(buffer.AsSpan(4), 1u);
        BitConverter.TryWriteBytes(buffer.AsSpan(8), (ulong)(2 * (step + 1)));
        BitConverter.TryWriteBytes(buffer.AsSpan(16), step);
        BitConverter.TryWriteBytes(buffer.AsSpan(24), (uint)particles.Count);
        BitConverter.TryWriteBytes(buffer.AsSpan(28), (uint)particles.Count);
        BitConverter.TryWriteBytes(buffer.AsSpan(40), time);
        for (var i = 0; i < particles.Count; i++)
        {
            var (_, p, temperature, material) = particles[i];
            var at = 64 + (16 * i);
            BitConverter.TryWriteBytes(buffer.AsSpan(at), p.X);
            BitConverter.TryWriteBytes(buffer.AsSpan(at + 4), p.Y);
            BitConverter.TryWriteBytes(buffer.AsSpan(at + 8), p.Z);
            BitConverter.TryWriteBytes(buffer.AsSpan(at + 12), temperature);
            BitConverter.TryWriteBytes(buffer.AsSpan(64 + (16 * particles.Count) + (2 * i)), (ushort)material);
        }

        using (var stream = new FileStream(path, FileMode.Create, FileAccess.Write, FileShare.ReadWrite | FileShare.Delete))
        {
            stream.Write(buffer);
        }

        return new SharedMemoryInfo { Path = path, SizeBytes = (ulong)size, LayoutVersion = 1 };
    }

    private static IEnumerable<(uint Id, Vec3 Position, float Temperature, int Material)> DemoParticleSet(double time)
    {
        uint id = 0;
        for (var x = 0; x < 5; x++)
        {
            for (var y = 0; y < 5; y++)
            {
                for (var z = 0; z < 5; z++)
                {
                    var wave = (float)(0.05 * Math.Sin(time + x));
                    yield return (id, V((x * 0.2f) - 0.4f, 1f + (y * 0.2f) + wave, (z * 0.2f) - 0.4f), 20f + (y * 2f), (int)(id % (uint)s_materials.Length));
                    id++;
                }
            }
        }
    }

    // ================================================================== Entities

    public EntityList ListEntities(ListEntitiesRequest request)
    {
        lock (_gate)
        {
            var list = new EntityList();
            list.Entities.Add(_entities.Values
                .Where(e => string.IsNullOrEmpty(request.Kind) || e.Kind == request.Kind)
                .Where(e => string.IsNullOrEmpty(request.Tag) || e.Tags.Contains(request.Tag))
                .Select(e => e.Clone()));
            return list;
        }
    }

    public Entity GetEntity(string id)
    {
        lock (_gate)
        {
            return Find(id).Clone();
        }
    }

    public Entity Move(MoveEntityRequest request)
    {
        if (request.Transform is null)
        {
            throw Invalid("transform ausente");
        }

        lock (_gate)
        {
            var entity = Find(request.Id);
            entity.Transform = request.Transform.Clone();
            entity.Transform.Rotation ??= new Quat { W = 1 };
            entity.Transform.Scale ??= V(1, 1, 1);
            ForgetMotion(entity.Id);
            return entity.Clone();
        }
    }

    public void Despawn(string id)
    {
        lock (_gate)
        {
            Find(id);
            _entities.Remove(id);
            _muscles.Remove(id);
            Log("info", "entidades", $"\"{id}\" removida");
        }
    }

    public BodyInfo InspectBody(string id)
    {
        lock (_gate)
        {
            var entity = Find(id);
            if (!HasBody(entity))
            {
                throw new RpcException(new Status(StatusCode.FailedPrecondition, $"a entidade \"{id}\" ({entity.Kind}) não tem corpo simulado"));
            }

            var activations = Activations(id);
            var body = new BodyInfo
            {
                Entity = id,
                CenterOfMass = V(entity.Transform.Translation.X, entity.Transform.Translation.Y + 1f, entity.Transform.Translation.Z),
                Pain = 0f,
                Temperature = 36.5f,
                Grounded = Grounded(entity),
            };
            body.Bones.Add(s_bones);
            body.Muscles.Add(s_muscles);
            body.Activations.Add(activations);
            body.Tensions.Add(activations.Select(a => a * 800f));
            body.JointAngles.Add(new float[s_bones.Length - 1]);
            return body;
        }
    }

    public void SendAction(ActionRequest request)
    {
        if (string.IsNullOrWhiteSpace(request.Action))
        {
            throw Invalid("ação vazia");
        }

        lock (_gate)
        {
            var entity = Find(request.Entity);
            CheckAction(request);
            Record(_actions, new FakeAction(request.Entity, request.Action, request.Value, request.X, request.Y, ToObjects(request.Params), _step));
            entity.Props["ultima_acao"] = Of(request.Action);
            if (request.Action == "andar" && !(_options.DemoWorld && entity.Id == "jogador"))
            {
                entity.Transform.Translation.X += request.X * 0.1f;
                entity.Transform.Translation.Z -= request.Y * 0.1f;
            }

            var extra = request.Params.Count == 0
                ? string.Empty
                : " {" + string.Join(", ", request.Params.Select(p => $"{p.Key}={Show(p.Value)}")) + "}";
            var axis = request.X != 0 || request.Y != 0
                ? string.Create(CultureInfo.InvariantCulture, $" ({request.X:0.##}; {request.Y:0.##})")
                : string.Empty;
            Log("info", "entidades", $"{request.Entity} faz a ação \"{request.Action}\"{axis}{extra}");
            PerformAction(entity, request);
        }
    }

    public void SetMuscles(MuscleRequest request)
    {
        lock (_gate)
        {
            var entity = Find(request.Entity);
            if (!HasBody(entity))
            {
                throw new RpcException(new Status(StatusCode.FailedPrecondition, $"a entidade \"{request.Entity}\" não tem corpo simulado"));
            }

            if (request.Activations.Count != s_muscles.Length)
            {
                throw Invalid($"esperadas {s_muscles.Length} ativações (uma por músculo), vieram {request.Activations.Count}");
            }

            _muscles[request.Entity] = request.Activations.Select(a => Math.Clamp(a, 0f, 1f)).ToArray();
        }
    }

    // ================================================================== Scene

    public ApplyOpsReply ApplyOps(ApplyOpsRequest request)
    {
        if (request.Ops.Count == 0)
        {
            throw Invalid("nenhuma operação");
        }

        var author = string.IsNullOrWhiteSpace(request.Author) ? "user" : request.Author;
        if (author is not ("user" or "claude" or "script" or "ai-builder"))
        {
            throw Invalid($"autor desconhecido \"{author}\" (use user, claude, script ou ai-builder)");
        }

        var parsed = new List<JsonNode>(request.Ops.Count);
        for (var i = 0; i < request.Ops.Count; i++)
        {
            try
            {
                parsed.Add(JsonNode.Parse(request.Ops[i].Json) ?? throw Invalid($"operação {i + 1}: JSON vazio"));
            }
            catch (JsonException ex)
            {
                throw Invalid($"operação {i + 1}: JSON inválido na linha {ex.LineNumber + 1}, posição {ex.BytePositionInLine + 1}");
            }
        }

        lock (_gate)
        {
            var before = Capture();
            var reply = new ApplyOpsReply();
            var descriptions = new List<string>();
            try
            {
                foreach (var op in parsed)
                {
                    var (variant, interpreted, id) = Interpret(op, author, out var description);
                    reply.Ids.Add(id);
                    descriptions.Add(description);
                    Record(_ops, new FakeAppliedOp(author, variant, op.ToJsonString(), interpreted, _step));
                    if (!request.SingleUndoStep)
                    {
                        PushHistory(author, description, before);
                        before = Capture();
                    }
                }
            }
            catch (RpcException)
            {
                Restore(before, includeTime: false);
                throw;
            }

            if (request.SingleUndoStep)
            {
                PushHistory(author, string.Join("; ", descriptions), before);
            }

            reply.HistoryLen = (ulong)_history.Count;
            return reply;
        }
    }

    private void PushHistory(string author, string description, WorldState before)
    {
        _history.RemoveAll(h => h.Undone);
        _history.Add(new HistoryItem((ulong)_history.Count, author, description, DateTimeOffset.UtcNow.ToUnixTimeMilliseconds(), before, Capture()));
    }

    /// <summary>
    /// Aplica uma operação no mundo falso (sob o lock), no JSON real de <c>world::edit::SceneOp</c>
    /// (<c>AdicionarEntidade</c>, <c>RemoverEntidade</c>, <c>Transformar</c>, <c>DefinirPropriedade</c>,
    /// <c>ColocarPrefab</c>, <c>Renomear</c>, <c>Camera</c>, <c>Jogo</c>, <c>Lote</c>...). Também aceita, como ação de
    /// regra, os efeitos do jogo <c>DefinirVar</c>, <c>ApagarVar</c> e <c>SomarVar</c>. Variantes reais sem efeito no
    /// mundo falso (<c>PintarMaterial</c>, <c>DefinirAmbiente</c>, <c>Fonte</c>...) só ficam registradas. Devolve a
    /// variante, se foi entendida, e o id afetado.
    /// </summary>
    private (string Variant, bool Interpreted, string Id) Interpret(JsonNode op, string author, out string description)
    {
        var (variant, fields) = Variant(op);
        var (interpreted, id) = InterpretCore(variant, fields, out description);
        Log("info", "cena", $"{author}: {description}");
        return (variant, interpreted, id);
    }

    private static (string Variant, JsonObject? Fields) Variant(JsonNode? op) => op switch
    {
        JsonObject obj when obj.Count == 1 => (obj.First().Key, obj.First().Value as JsonObject),
        JsonValue v when v.TryGetValue<string>(out var unit) => (unit, null),
        _ => throw Invalid("operação de cena deve ser {\"Variante\": {...}} ou \"Variante\""),
    };

    private (bool Interpreted, string Id) InterpretCore(string variant, JsonObject? fields, out string description)
    {
        string Text(string key)
        {
            var node = fields?[key];
            if (node is JsonValue value && value.TryGetValue<string>(out var s) && !string.IsNullOrWhiteSpace(s))
            {
                return s;
            }

            throw Invalid($"{variant}: campo \"{key}\" ausente ou vazio");
        }

        string? OptText(string key) =>
            fields?[key] is JsonValue value && value.TryGetValue<string>(out var s) && !string.IsNullOrWhiteSpace(s) ? s : null;

        string id;
        switch (variant)
        {
            case "ColocarPrefab" or "PlacePrefab":
                {
                    var path = OptText("caminho") ?? Text("prefab");
                    id = OptText("id") ?? UniqueId(Path.GetFileName(path).Replace(".prefab.ron", string.Empty, StringComparison.Ordinal));
                    if (_entities.ContainsKey(id))
                    {
                        throw Invalid($"já existe uma entidade '{id}'");
                    }

                    var entity = NewEntity(id, OptText("nome") ?? id, "prefab", TransformOf(fields?["transform"]) ?? At(0, 0, 0));
                    entity.Props["prefab"] = Of(path);
                    if (fields?["params"] is JsonObject parameters)
                    {
                        foreach (var (key, value) in parameters)
                        {
                            entity.Props[key] = OfJson(value);
                        }
                    }

                    _entities[id] = entity;
                    description = $"Colocar prefab '{path}' como '{id}'";
                    return (true, id);
                }

            case "AdicionarEntidade":
                {
                    var e = fields?["entidade"] as JsonObject ?? throw Invalid("AdicionarEntidade: campo \"entidade\" ausente");
                    id = e["id"] is JsonValue v && v.TryGetValue<string>(out var s) && !string.IsNullOrWhiteSpace(s)
                        ? s
                        : throw Invalid("AdicionarEntidade: entidade sem id");
                    if (_entities.ContainsKey(id))
                    {
                        throw Invalid($"já existe uma entidade '{id}'");
                    }

                    var (kindVariant, kindFields) = Variant(e["kind"] ?? throw Invalid("AdicionarEntidade: entidade sem kind"));
                    var name = e["nome"] is JsonValue n && n.TryGetValue<string>(out var nome) ? nome : id;
                    var entity = NewEntity(id, name, KindOf(kindVariant, kindFields), TransformOf(e["transform"]) ?? At(0, 0, 0));
                    if (e["tags"] is JsonArray tags)
                    {
                        entity.Tags.Add(tags.Select(t => t?.GetValue<string>() ?? string.Empty).Where(t => t.Length > 0));
                    }

                    if (kindFields is not null)
                    {
                        foreach (var (key, value) in kindFields)
                        {
                            if (key == "props" && value is JsonObject props)
                            {
                                foreach (var (pk, pv) in props)
                                {
                                    entity.Props[pk] = OfJson(pv);
                                }
                            }
                            else if (value is not null)
                            {
                                entity.Props[key] = OfJson(value);
                            }
                        }
                    }

                    _entities[id] = entity;
                    description = $"Adicionar {kindVariant} '{id}'";
                    return (true, id);
                }

            case "Transformar" or "SetTransform":
                id = Text("id");
                Find(id).Transform = TransformOf(fields?["transform"]) ?? throw Invalid($"{variant}: campo \"transform\" inválido");
                description = $"Transformar '{id}'";
                return (true, id);
            case "RemoverEntidade" or "Delete":
                id = Text("id");
                Find(id);
                _entities.Remove(id);
                description = $"Remover '{id}'";
                return (true, id);
            case "Renomear":
                {
                    id = Text("id");
                    var entity = Find(id);
                    if (OptText("nome") is { } novoNome)
                    {
                        entity.Name = novoNome;
                    }

                    if (OptText("novo_id") is { } novoId && novoId != id)
                    {
                        if (_entities.ContainsKey(novoId))
                        {
                            throw Invalid($"já existe uma entidade '{novoId}'");
                        }

                        _entities.Remove(id);
                        entity.Id = novoId;
                        _entities[novoId] = entity;
                        id = novoId;
                    }

                    description = $"Renomear '{id}'";
                    return (true, id);
                }

            case "DefinirPropriedade":
                {
                    var path = Text("caminho");
                    var hasValue = fields?.ContainsKey("valor") == true && fields["valor"] is not null;
                    var value = hasValue ? OfJson(fields!["valor"]) : null;
                    if (OptText("id") is not { } entityId)
                    {
                        if (path.StartsWith("variaveis.", StringComparison.Ordinal))
                        {
                            SetInitialVar(path["variaveis.".Length..], value);
                        }

                        description = $"Definir '{path}' da cena";
                        return (true, string.Empty);
                    }

                    id = entityId;
                    var entity = Find(id);
                    switch (path)
                    {
                        case "nome":
                            entity.Name = value is null ? id : Show(value).Trim('"');
                            break;
                        case "tags":
                            entity.Tags.Clear();
                            if (fields!["valor"] is JsonArray list)
                            {
                                entity.Tags.Add(list.Select(t => t?.GetValue<string>() ?? string.Empty).Where(t => t.Length > 0));
                            }

                            break;
                        case "transform":
                            entity.Transform = TransformOf(fields?["valor"]) ?? throw Invalid("DefinirPropriedade: transform inválido");
                            break;
                        default:
                            {
                                var key = path.StartsWith("kind.props.", StringComparison.Ordinal) ? path["kind.props.".Length..] : path;
                                if (value is null)
                                {
                                    entity.Props.Remove(key);
                                }
                                else
                                {
                                    entity.Props[key] = value;
                                }

                                break;
                            }
                    }

                    description = $"Definir '{path}' de '{id}'";
                    return (true, id);
                }

            case "Camera":
                return InterpretCamera(fields, out description);
            case "Jogo":
                {
                    var (gameVariant, gameFields) = Variant(fields is null ? null : JsonNode.Parse(fields.ToJsonString()));
                    return InterpretGame(gameVariant, gameFields, out description);
                }

            case "Lote":
                {
                    var ops = fields?["ops"] as JsonArray ?? [];
                    var ids = new List<string>();
                    foreach (var inner in ops)
                    {
                        var (v, f) = Variant(inner);
                        var (_, innerId) = InterpretCore(v, f, out _);
                        ids.Add(innerId);
                    }

                    description = OptText("descricao") ?? $"Lote de {ops.Count} operações";
                    return (true, ids.LastOrDefault() ?? string.Empty);
                }

            // Ações de regra (efeitos do jogo) e o atalho antigo do SDK.
            case "DefinirVar" or "SetVar":
                {
                    var name = OptText("nome") ?? Text("name");
                    var value = OfJson(fields?["valor"] ?? fields?["value"]);
                    _vars[name] = value;
                    description = $"Definir variável {name} = {Show(value)}";
                    return (true, name);
                }

            case "ApagarVar":
                {
                    var name = Text("nome");
                    _vars.Remove(name);
                    description = $"Apagar variável {name}";
                    return (true, name);
                }

            case "SomarVar":
                {
                    var name = Text("nome");
                    var current = _vars.TryGetValue(name, out var v) ? AsNumber(v) ?? 0 : 0;
                    var delta = fields?["delta"]?.GetValue<double>() ?? 0;
                    _vars[name] = Of(current + delta);
                    description = $"Somar {delta} a {name}";
                    return (true, name);
                }

            default:
                id = OptText("id") ?? string.Empty;
                description = $"{variant} (só registrada pela FakeEngine)";
                return (false, id);
        }
    }

    /// <summary>Operações de regras de jogo (<c>{"Jogo": GameOp}</c>).</summary>
    private (bool Interpreted, string Id) InterpretGame(string variant, JsonObject? fields, out string description)
    {
        string Text(string key) =>
            fields?[key] is JsonValue value && value.TryGetValue<string>(out var s) && !string.IsNullOrWhiteSpace(s)
                ? s
                : throw Invalid($"Jogo.{variant}: campo \"{key}\" ausente ou vazio");

        switch (variant)
        {
            case "DefinirVariavel":
                {
                    var name = Text("nome");
                    var hasValue = fields?.ContainsKey("valor") == true && fields["valor"] is not null;
                    SetInitialVar(name, hasValue ? OfJson(fields!["valor"]) : null);
                    description = $"Variável inicial {name}";
                    return (true, name);
                }

            case "AddTrigger":
                {
                    var id = Text("id");
                    if (_entities.ContainsKey(id))
                    {
                        throw Invalid($"AddTrigger: já existe uma entidade \"{id}\"");
                    }

                    var center = Vec3Of(fields?["center"]) ?? throw Invalid("AddTrigger: campo \"center\" inválido");
                    var half = Vec3Of(fields?["half_extents"]) ?? throw Invalid("AddTrigger: campo \"half_extents\" inválido");
                    var trigger = NewEntity(id, id, "trigger", At(center.X, center.Y, center.Z));
                    trigger.Props["half_extents"] = Of(new[] { half.X, half.Y, half.Z });
                    trigger.Props["raio"] = Of(Math.Max(half.X, Math.Max(half.Y, half.Z)));
                    if (fields?["filter_tag"] is JsonValue tag && tag.TryGetValue<string>(out var filter))
                    {
                        trigger.Props["filter_tag"] = Of(filter);
                    }

                    _entities[id] = trigger;
                    description = $"Gatilho '{id}'";
                    return (true, id);
                }

            case "AddRule":
                {
                    var id = Text("id");
                    var when = Text("when");
                    if (!_evaluator.Evaluate(when, out var error) && error is not null)
                    {
                        throw Invalid($"AddRule {id}: condição inválida: {error}");
                    }

                    var then = fields?["then"] as JsonArray ?? [];
                    _rules.RemoveAll(r => r.Id == id);
                    _rules.Add(new SceneRule(id, when, then.Where(n => n is not null).Select(n => n!.DeepClone()).ToList(), fields?["once"]?.GetValue<bool>() ?? true));
                    description = $"Regra '{id}' quando {when}";
                    return (true, id);
                }

            case "Lote":
                {
                    var ops = fields?["ops"] as JsonArray ?? [];
                    var last = string.Empty;
                    foreach (var inner in ops)
                    {
                        var (v, f) = Variant(inner);
                        (_, last) = InterpretGame(v, f, out _);
                    }

                    description = $"Lote de {ops.Count} operações de jogo";
                    return (true, last);
                }

            default:
                description = $"Jogo.{variant} (só registrada pela FakeEngine)";
                return (false, fields?["id"] is JsonValue idValue && idValue.TryGetValue<string>(out var s) ? s : string.Empty);
        }
    }

    /// <summary>Operações de câmera (<c>{"Camera": CameraOp}</c>).</summary>
    private (bool Interpreted, string Id) InterpretCamera(JsonObject? fields, out string description)
    {
        var (variant, inner) = Variant(fields is null ? null : JsonNode.Parse(fields.ToJsonString()));
        switch (variant)
        {
            case "Adicionar" or "Atualizar":
                {
                    var c = inner?["camera"] as JsonObject ?? throw Invalid($"Camera.{variant}: campo \"camera\" ausente");
                    var id = c["id"]?.GetValue<string>() ?? throw Invalid($"Camera.{variant}: câmera sem id");
                    var exists = _cameras.TryGetValue(id, out var existing);
                    if (variant == "Adicionar" && exists)
                    {
                        throw Invalid($"já existe a câmera '{id}'");
                    }

                    if (variant == "Atualizar" && !exists)
                    {
                        throw NotFound($"câmera \"{id}\" não existe");
                    }

                    _cameras[id] = new Camera
                    {
                        Id = id,
                        Name = c["name"]?.GetValue<string>() ?? id,
                        ModeJson = c["mode"]?.ToJsonString() ?? "\"Free\"",
                        FovDeg = c["fov_deg"]?.GetValue<float>() ?? 60f,
                        Active = existing?.Active ?? false,
                    };
                    description = $"{(variant == "Adicionar" ? "Adicionar" : "Atualizar")} câmera '{id}'";
                    return (true, id);
                }

            case "Remover":
                {
                    var id = inner?["id"]?.GetValue<string>() ?? throw Invalid("Camera.Remover: sem id");
                    if (!_cameras.Remove(id))
                    {
                        throw NotFound($"câmera \"{id}\" não existe");
                    }

                    description = $"Remover câmera '{id}'";
                    return (true, id);
                }

            case "Ativar":
                {
                    var id = inner?["id"]?.GetValue<string>();
                    foreach (var c in _cameras.Values)
                    {
                        c.Active = c.Id == id;
                    }

                    description = $"Ativar câmera '{id ?? "nenhuma"}'";
                    return (true, id ?? string.Empty);
                }

            default:
                description = $"Camera.{variant} (só registrada pela FakeEngine)";
                return (false, string.Empty);
        }
    }

    private void SetInitialVar(string name, Value? value)
    {
        if (value is null)
        {
            _vars.Remove(name);
        }
        else
        {
            _vars[name] = value;
        }
    }

    private string UniqueId(string baseName)
    {
        var name = string.IsNullOrWhiteSpace(baseName) ? "entidade" : baseName;
        var candidate = name;
        for (var k = 2; _entities.ContainsKey(candidate); k++)
        {
            candidate = $"{name}{k}";
        }

        return candidate;
    }

    /// <summary>Tipo do contrato (<c>Entity.kind</c>) para uma variante de <c>EntityKind</c>.</summary>
    private static string KindOf(string variant, JsonObject? fields) => variant switch
    {
        "Asset" => "asset",
        "Gerador" => "generator",
        "Sdf" => "sdf",
        "Corpo" => fields?["controlador"]?.GetValue<string>() is "jogador" ? "player" : "body",
        "Prefab" => "prefab",
        "Camera" => "camera",
        "Fonte" => "source",
        "PinturaMaterial" => "paint",
        "Marcador" => fields?["tipo"]?.GetValue<string>() switch
        {
            "spawn" => "spawn",
            "gatilho" or "trigger" => "trigger",
            "npc" => "npc",
            _ => "marker",
        },
        "Luz" => "light",
        _ => variant.ToLowerInvariant(),
    };

    public History Undo()
    {
        lock (_gate)
        {
            var last = _history.LastOrDefault(h => !h.Undone)
                       ?? throw new RpcException(new Status(StatusCode.FailedPrecondition, "nada para desfazer"));
            Restore(last.Before, includeTime: false);
            last.Undone = true;
            Log("info", "cena", $"desfeito: {last.Description}");
            return HistoryCore();
        }
    }

    public History Redo()
    {
        lock (_gate)
        {
            var next = _history.FirstOrDefault(h => h.Undone)
                       ?? throw new RpcException(new Status(StatusCode.FailedPrecondition, "nada para refazer"));
            Restore(next.After, includeTime: false);
            next.Undone = false;
            Log("info", "cena", $"refeito: {next.Description}");
            return HistoryCore();
        }
    }

    public History GetHistory()
    {
        lock (_gate)
        {
            return HistoryCore();
        }
    }

    private History HistoryCore()
    {
        var history = new History();
        history.Entries.Add(_history.Select(h => new HistoryEntry
        {
            Index = h.Index,
            Author = h.Author,
            Description = h.Description,
            TimestampMs = h.TimestampMs,
            Undone = h.Undone,
        }));
        return history;
    }

    public EngineInfo LoadScene(string path)
    {
        if (string.IsNullOrWhiteSpace(path))
        {
            throw Invalid("caminho da cena vazio");
        }

        if (!path.EndsWith(".scene.ron", StringComparison.OrdinalIgnoreCase))
        {
            throw Invalid($"\"{path}\" não é uma cena (*.scene.ron)");
        }

        lock (_gate)
        {
            _scene = path.Replace('\\', '/');
            ResetWorld();
            Log("info", "cena", $"cena carregada: {_scene} (mundo de demonstração recriado)");
            return InfoCore();
        }
    }

    public void SaveScene(string path)
    {
        lock (_gate)
        {
            var target = string.IsNullOrWhiteSpace(path) ? _scene : path.Replace('\\', '/');
            Log("info", "cena", $"cena salva (em memória): {target}");
        }
    }

    public SceneText GetText()
    {
        lock (_gate)
        {
            var sb = new StringBuilder();
            sb.AppendLine(CultureInfo.InvariantCulture, $"// Cena da FakeEngine ({_scene}): texto gerado do estado em memória.");
            sb.AppendLine("(");
            sb.AppendLine("    version: 1,");
            sb.AppendLine("    entities: [");
            foreach (var e in _entities.Values)
            {
                var p = e.Transform.Translation;
                sb.AppendLine(CultureInfo.InvariantCulture, $"        (id: \"{e.Id}\", name: \"{e.Name}\", kind: \"{e.Kind}\", pos: ({p.X:0.###}, {p.Y:0.###}, {p.Z:0.###}), tags: [{string.Join(", ", e.Tags.Select(t => $"\"{t}\""))}]),");
            }

            sb.AppendLine("    ],");
            sb.AppendLine("    vars: {");
            foreach (var (name, value) in _vars)
            {
                sb.AppendLine(CultureInfo.InvariantCulture, $"        \"{name}\": {Show(value)},");
            }

            sb.AppendLine("    },");
            sb.AppendLine("    rules: [");
            foreach (var rule in _rules)
            {
                sb.AppendLine(CultureInfo.InvariantCulture, $"        (id: \"{rule.Id}\", when: \"{rule.When.Replace("\"", "\\\"", StringComparison.Ordinal)}\", once: {(rule.Once ? "true" : "false")}),");
            }

            sb.AppendLine("    ],");
            sb.AppendLine(")");
            return new SceneText { Path = _scene, Ron = sb.ToString() };
        }
    }

    // ================================================================== Cameras

    public CameraList ListCameras()
    {
        lock (_gate)
        {
            var list = new CameraList();
            list.Cameras.Add(_cameras.Values.Select(c => c.Clone()));
            return list;
        }
    }

    public Camera UpsertCamera(Camera camera)
    {
        if (string.IsNullOrWhiteSpace(camera.Id))
        {
            throw Invalid("câmera sem id");
        }

        try
        {
            var mode = JsonNode.Parse(camera.ModeJson);
            if (mode is not (JsonObject { Count: 1 } or JsonValue))
            {
                throw Invalid("mode_json deve ser uma variante de CameraMode ({\"Free\": {...}})");
            }
        }
        catch (JsonException ex)
        {
            throw Invalid($"mode_json inválido na linha {ex.LineNumber + 1}, posição {ex.BytePositionInLine + 1}");
        }

        if (!(camera.FovDeg is > 1 and < 179))
        {
            throw Invalid("fov_deg fora de (1, 179)");
        }

        lock (_gate)
        {
            var stored = camera.Clone();
            stored.Active = _cameras.TryGetValue(camera.Id, out var existing) && existing.Active;
            if (string.IsNullOrWhiteSpace(stored.Name))
            {
                stored.Name = stored.Id;
            }

            _cameras[camera.Id] = stored;
            Log("info", "câmeras", $"câmera \"{camera.Id}\" gravada: {camera.ModeJson}");
            return stored.Clone();
        }
    }

    public Camera SetActiveCamera(SetActiveCameraRequest request)
    {
        lock (_gate)
        {
            if (!_cameras.TryGetValue(request.Id, out var camera))
            {
                throw NotFound($"câmera \"{request.Id}\" não existe");
            }

            foreach (var c in _cameras.Values)
            {
                c.Active = ReferenceEquals(c, camera);
            }

            var how = request.TransitionS > 0
                ? string.Create(CultureInfo.InvariantCulture, $"transição suave de {request.TransitionS:0.##} s")
                : "corte seco";
            Log("info", "câmeras", $"câmera ativa: {request.Id} ({how})");
            return camera.Clone();
        }
    }

    // ================================================================== Game

    public Value GetVar(string name)
    {
        lock (_gate)
        {
            return _vars.TryGetValue(name, out var value) ? value.Clone() : throw NotFound($"variável \"{name}\" não existe");
        }
    }

    public void SetVar(SetVarRequest request)
    {
        if (string.IsNullOrWhiteSpace(request.Name))
        {
            throw Invalid("variável sem nome");
        }

        lock (_gate)
        {
            if (request.Value is null || request.Value.KindCase == Value.KindOneofCase.None)
            {
                _vars.Remove(request.Name);
            }
            else
            {
                _vars[request.Name] = request.Value.Clone();
            }
        }

        Changed?.Invoke();
    }

    public VarMap GetVars()
    {
        lock (_gate)
        {
            var map = new VarMap();
            foreach (var (name, value) in _vars)
            {
                map.Vars[name] = value.Clone();
            }

            return map;
        }
    }

    public ObjectiveList GetObjectives()
    {
        lock (_gate)
        {
            var list = new ObjectiveList { Outcome = _outcome };
            list.Objectives.Add(_objectives.Select(o => o.Clone()));
            return list;
        }
    }

    public void FireEvent(FireEventRequest request)
    {
        if (string.IsNullOrWhiteSpace(request.Type))
        {
            throw Invalid("evento sem tipo");
        }

        if (request.Type == "tick")
        {
            throw Invalid("\"tick\" é reservado ao núcleo");
        }

        lock (_gate)
        {
            Emit(request.Type, request.Source, request.Target, request.Data);
            var who = request.Source.Length == 0 && request.Target.Length == 0 ? string.Empty : $" ({request.Source} → {request.Target})";
            var data = request.Data.Count == 0 ? string.Empty : " {" + string.Join(", ", request.Data.Select(p => $"{p.Key}={Show(p.Value)}")) + "}";
            Log("info", "eventos", $"evento \"{request.Type}\"{who}{data}");
        }
    }

    public ConditionReply Evaluate(string expression)
    {
        lock (_gate)
        {
            var value = _evaluator.Evaluate(expression, out var error);
            return new ConditionReply { Value = value, Error = error ?? string.Empty };
        }
    }

    Value? IConditionWorld.Var(string name) => _vars.TryGetValue(name, out var v) ? v : null;

    Entity? IConditionWorld.Entity(string id) => _entities.TryGetValue(id, out var e) ? e : null;

    double IConditionWorld.Time => _time;

    bool IConditionWorld.HasItem(string entity, string item) => ItemCount(entity, item) > 0;

    string IConditionWorld.ObjectiveStatus(string id) => ObjectiveStatusCore(id);

    private string ObjectiveStatusCore(string id) => _objectives.FirstOrDefault(o => o.Id == id)?.Status ?? string.Empty;

    // ================================================================== Snapshots

    public SnapshotInfo SaveSnapshot(string name)
    {
        if (string.IsNullOrWhiteSpace(name) || name.IndexOfAny(Path.GetInvalidFileNameChars()) >= 0)
        {
            throw Invalid($"nome de snapshot inválido \"{name}\"");
        }

        lock (_gate)
        {
            return SaveSnapshotCore(name.Trim()).Clone();
        }
    }

    private SnapshotInfo SaveSnapshotCore(string name)
    {
        var state = Capture();
        var info = new SnapshotInfo
        {
            Name = name,
            Path = $".evengia/snapshots/{name}.evsnap",
            Step = _step,
            WorldYears = _worldYears,
            SizeBytes = (ulong)(64 + (_entities.Count * 256) + (_vars.Count * 32)),
            FormatVersion = 1,
        };
        _snapshots[name] = (info, state);
        Log("info", "snapshots", $"snapshot \"{name}\" gravado no passo {_step}");
        return info;
    }

    public SimState LoadSnapshot(string name)
    {
        lock (_gate)
        {
            if (!_snapshots.TryGetValue(name, out var snapshot))
            {
                throw NotFound($"snapshot \"{name}\" não existe");
            }

            Restore(snapshot.State, includeTime: true);
            Log("info", "snapshots", $"snapshot \"{name}\" carregado (passo {_step})");
            return StateCore();
        }
    }

    public SnapshotList ListSnapshots()
    {
        lock (_gate)
        {
            var list = new SnapshotList();
            list.Snapshots.Add(_snapshots.Values.OrderBy(s => s.Info.Name, StringComparer.Ordinal).Select(s => s.Info.Clone()));
            return list;
        }
    }

    public void StartRecording(string path)
    {
        if (string.IsNullOrWhiteSpace(path))
        {
            throw Invalid("caminho do replay vazio");
        }

        lock (_gate)
        {
            if (_recording is not null)
            {
                throw new RpcException(new Status(StatusCode.FailedPrecondition, $"já gravando um replay em \"{_recording.Value.Path}\""));
            }

            _recording = (path, _step);
            Log("info", "replays", $"gravando replay em {path} a partir do passo {_step}");
        }
    }

    public ReplayInfo StopRecording()
    {
        lock (_gate)
        {
            if (_recording is not { } recording)
            {
                throw new RpcException(new Status(StatusCode.FailedPrecondition, "nenhum replay sendo gravado"));
            }

            _recording = null;
            var info = new ReplayInfo { Path = recording.Path, Seed = 42, Steps = _step - recording.StartStep, FinalHash = StateHash() };
            _replays[recording.Path] = info;
            Log("info", "replays", $"replay {recording.Path}: {info.Steps} passo(s)");
            return info.Clone();
        }
    }

    public ReplayInfo PlayReplay(string path)
    {
        lock (_gate)
        {
            if (!_replays.TryGetValue(path, out var info))
            {
                throw NotFound($"replay \"{path}\" não existe");
            }

            Log("info", "replays", $"reproduzindo {path} ({info.Steps} passo(s))");
            return info.Clone();
        }
    }

    // ================================================================== Media

    public Image Screenshot(ScreenshotRequest request)
    {
        if (!s_debugViews.Contains(request.DebugView))
        {
            throw Invalid($"visualização de depuração desconhecida \"{request.DebugView}\"");
        }

        var width = request.Width == 0 ? 320 : (int)Math.Min(request.Width, 1920);
        var height = request.Height == 0 ? 180 : (int)Math.Min(request.Height, 1080);
        ulong step;
        lock (_gate)
        {
            var camera = request.Camera ?? string.Empty;
            if (camera.StartsWith("head:", StringComparison.Ordinal))
            {
                var entity = Find(camera["head:".Length..]);
                if (!HasBody(entity))
                {
                    throw new RpcException(new Status(StatusCode.FailedPrecondition, $"\"{entity.Id}\" não tem cabeça (sem corpo)"));
                }
            }
            else if (camera.Length > 0 && camera != "editor" && !_cameras.ContainsKey(camera))
            {
                throw NotFound($"câmera \"{camera}\" não existe");
            }

            step = _step;
        }

        return new Image { Width = (uint)width, Height = (uint)height, Png = ByteString.CopyFrom(PngWriter.Gradient(width, height, step)) };
    }

    // ================================================================== Scripts

    public void ReportStatus(ScriptStatus status)
    {
        FakeScriptStatus report;
        lock (_gate)
        {
            report = new FakeScriptStatus(
                status.Host,
                status.State,
                status.Scripts.ToList(),
                status.Diagnostics.Select(d => new FakeDiagnostic(d.File, (int)d.Line, (int)d.Column, d.Severity, d.Code, d.Message)).ToList(),
                status.LastReloadMs,
                status.ReloadCount,
                DateTimeOffset.Now,
                ++_statusSequence);
            _scriptStatus = report;
            var scripts = report.Scripts.Count == 0 ? "nenhum" : string.Join(", ", report.Scripts);
            Log(
                report.State == "ok" ? "info" : "error",
                "scripts",
                $"{report.Host}: estado {report.State}, scripts [{scripts}], última carga {report.LastReloadMs} ms, recargas {report.ReloadCount}");
            foreach (var d in report.Diagnostics)
            {
                Log(d.Severity == "error" ? "error" : "warn", "scripts", d.ToString());
            }
        }

        Changed?.Invoke();
    }

    public ScriptStatus GetScriptStatus()
    {
        lock (_gate)
        {
            if (_scriptStatus is not { } s)
            {
                return new ScriptStatus();
            }

            var status = new ScriptStatus
            {
                Host = s.Host,
                State = s.State,
                LastReloadMs = s.LastReloadMs,
                ReloadCount = s.ReloadCount,
            };
            status.Scripts.Add(s.Scripts);
            status.Diagnostics.Add(s.Diagnostics.Select(d => new Diagnostic
            {
                File = d.File,
                Line = (uint)d.Line,
                Column = (uint)d.Column,
                Severity = d.Severity,
                Code = d.Code,
                Message = d.Message,
            }));
            return status;
        }
    }

    // ================================================================== leituras para a API pública e o controle HTTP

    public FakeScriptStatus? ScriptStatusSnapshot()
    {
        lock (_gate)
        {
            return _scriptStatus;
        }
    }

    public object? VarSnapshot(string name)
    {
        lock (_gate)
        {
            return _vars.TryGetValue(name, out var v) ? ToObject(v) : null;
        }
    }

    public bool HasVar(string name)
    {
        lock (_gate)
        {
            return _vars.ContainsKey(name);
        }
    }

    public IReadOnlyDictionary<string, object?> VarsSnapshot()
    {
        lock (_gate)
        {
            return ToObjects(_vars);
        }
    }

    public void SetVarFromHost(string name, object? value) =>
        SetVar(new SetVarRequest { Name = name, Value = Of(value) });

    public void FireFromHost(string type, string source, string target, IReadOnlyDictionary<string, object?>? data)
    {
        var request = new FireEventRequest { Type = type, Source = source ?? string.Empty, Target = target ?? string.Empty };
        if (data is not null)
        {
            foreach (var (key, value) in data)
            {
                request.Data[key] = Of(value);
            }
        }

        FireEvent(request);
    }

    public IReadOnlyList<FakeLogLine> LogsSnapshot() => Copy(_logs);

    public IReadOnlyList<FakeAppliedOp> OpsSnapshot() => Copy(_ops);

    public IReadOnlyList<FakeAction> ActionsSnapshot() => Copy(_actions);

    public IReadOnlyList<FakeEvent> EventsSnapshot() => Copy(_events);

    public IReadOnlyList<object> EntitiesSnapshot()
    {
        lock (_gate)
        {
            return _entities.Values.Select(e => (object)new
            {
                id = e.Id,
                name = e.Name,
                kind = e.Kind,
                position = new[] { e.Transform.Translation.X, e.Transform.Translation.Y, e.Transform.Translation.Z },
                alive = e.Alive,
                tags = e.Tags.ToArray(),
                props = ToObjects(e.Props),
            }).ToList();
        }
    }

    private IReadOnlyList<T> Copy<T>(List<T> list)
    {
        lock (_gate)
        {
            return list.ToList().AsReadOnly();
        }
    }

    // ================================================================== estado do mundo

    private void ResetWorld()
    {
        _entities.Clear();
        _vars.Clear();
        _cameras.Clear();
        _muscles.Clear();
        _objectives.Clear();
        _rules.Clear();
        _history.Clear();
        _outcome = "playing";
        _playerInTrigger = false;

        var player = NewEntity("jogador", "Jogador", "player", At(0, 0, 0));
        player.Tags.Add("jogador");
        var npc = NewEntity("npc1", "Ferreiro", "npc", At(0, 0, 2));
        npc.Tags.Add("npc");
        var door = NewEntity("porta1", "Porta da forja", "prefab", At(8, 0, 0));
        door.Props["aberta"] = Of(false);
        door.Props["prefab"] = Of("porta");
        var trigger = NewEntity("gatilho_npc", "Perto do ferreiro", "trigger", At(0, 0, 0));
        trigger.Props["raio"] = Of(1.5);
        var key = NewEntity("chave1", "Chave", "asset", At(4, 0, 0));
        key.Tags.Add("item");
        key.Props["item"] = Of("chave");
        foreach (var e in new[] { player, npc, door, trigger, key })
        {
            _entities[e.Id] = e;
        }

        ResetGameplay();

        _vars["chaves"] = Of(0L);
        _cameras["cam_principal"] = new Camera
        {
            Id = "cam_principal",
            Name = "Câmera principal",
            ModeJson = "{\"Free\":{\"position\":[0.0,3.0,10.0],\"yaw\":0.0,\"pitch\":-15.0}}",
            FovDeg = 60,
            Active = true,
        };
        _cameras["cam_jogador"] = new Camera
        {
            Id = "cam_jogador",
            Name = "Terceira pessoa",
            ModeJson = "{\"ThirdPerson\":{\"target\":\"jogador\",\"distance\":4.0,\"height\":1.6,\"min_distance\":0.5,\"spring\":8.0,\"yaw\":0.0,\"pitch\":-10.0}}",
            FovDeg = 60,
        };
        _objectives.Add(new Objective { Id = "pegar_chave", Title = "Pegar a chave", Status = "active" });
        var door2 = new Objective { Id = "abrir_porta", Title = "Abrir a porta da forja", Status = "locked" };
        door2.DependsOn.Add("pegar_chave");
        _objectives.Add(door2);
        _objectives.Add(new Objective { Id = "falar_npc", Title = "Falar com o ferreiro", Status = "active", Optional = true });
    }

    private static Entity NewEntity(string id, string name, string kind, Transform at) => new()
    {
        Id = id,
        Name = name,
        Kind = kind,
        Transform = at,
        Alive = true,
        Health = 100,
    };

    private WorldState Capture() => new(
        _entities.ToDictionary(kv => kv.Key, kv => kv.Value.Clone(), StringComparer.Ordinal),
        _vars.ToDictionary(kv => kv.Key, kv => kv.Value.Clone(), StringComparer.Ordinal),
        _cameras.ToDictionary(kv => kv.Key, kv => kv.Value.Clone(), StringComparer.Ordinal),
        _objectives.Select(o => o.Clone()).ToList(),
        _rules.Select(r => r.Clone()).ToList(),
        _outcome,
        _step,
        _time,
        _worldYears,
        _play.Clone());

    private void Restore(WorldState state, bool includeTime)
    {
        _entities.Clear();
        foreach (var (id, e) in state.Entities)
        {
            _entities[id] = e.Clone();
        }

        _vars.Clear();
        foreach (var (name, v) in state.Vars)
        {
            _vars[name] = v.Clone();
        }

        _cameras.Clear();
        foreach (var (id, c) in state.Cameras)
        {
            _cameras[id] = c.Clone();
        }

        _objectives.Clear();
        _objectives.AddRange(state.Objectives.Select(o => o.Clone()));
        _rules.Clear();
        _rules.AddRange(state.Rules.Select(r => r.Clone()));
        _outcome = state.Outcome;
        _play = state.Gameplay.Clone();
        if (includeTime)
        {
            _step = state.Step;
            _time = state.Time;
            _worldYears = state.WorldYears;
            foreach (var sub in _subscribers)
            {
                sub.LastTickTime = _time;
            }
        }
    }

    private Entity Find(string id) =>
        _entities.TryGetValue(id ?? string.Empty, out var entity) ? entity : throw NotFound($"entidade \"{id}\" não existe");

    private float[] Activations(string id) =>
        _muscles.TryGetValue(id, out var a) ? a : new float[s_muscles.Length];

    private static bool HasBody(Entity e) => e.Kind is "body" or "npc" or "player";

    private static double Distance(Entity a, Entity b)
    {
        var p = a.Transform.Translation;
        var q = b.Transform.Translation;
        var (dx, dy, dz) = (p.X - q.X, p.Y - q.Y, p.Z - q.Z);
        return Math.Sqrt((dx * dx) + (dy * dy) + (dz * dz));
    }

    private ulong StateHash()
    {
        const ulong prime = 1099511628211;
        var hash = 14695981039346656037;
        void Mix(string text)
        {
            foreach (var c in text)
            {
                hash = (hash ^ c) * prime;
            }
        }

        Mix(_step.ToString(CultureInfo.InvariantCulture));
        foreach (var e in _entities.Values)
        {
            var p = e.Transform.Translation;
            Mix(string.Create(CultureInfo.InvariantCulture, $"{e.Id}:{p.X:0.###},{p.Y:0.###},{p.Z:0.###}"));
        }

        foreach (var (name, v) in _vars)
        {
            Mix($"{name}={Show(v)}");
        }

        return hash;
    }

    private void Record<T>(List<T> list, T item)
    {
        list.Add(item);
        if (list.Count > MaxRecords)
        {
            list.RemoveRange(0, list.Count - MaxRecords);
        }
    }

    private static RpcException Invalid(string message) => new(new Status(StatusCode.InvalidArgument, message));

    private static RpcException NotFound(string message) => new(new Status(StatusCode.NotFound, message));

    // ================================================================== fim

    /// <summary>Para a simulação e fecha os fluxos de eventos (as assinaturas terminam normalmente).</summary>
    public async Task StopAsync()
    {
        await _stopping.CancelAsync().ConfigureAwait(false);
        if (_loop is not null)
        {
            await _loop.ConfigureAwait(false);
        }

        lock (_gate)
        {
            foreach (var sub in _subscribers)
            {
                sub.Channel.Writer.TryComplete();
            }

            _subscribers.Clear();
        }

        if (_sharedDir is not null)
        {
            try
            {
                Directory.Delete(_sharedDir, recursive: true);
            }
            catch (IOException)
            {
            }
            catch (UnauthorizedAccessException)
            {
            }
        }
    }

    public void Dispose() => _stopping.Dispose();

    /// <summary>Um cliente de <c>Events.Subscribe</c>.</summary>
    internal sealed class Subscriber(string[] prefixes, uint tickEvery, string client, double now)
    {
        public Channel<GameEvent> Channel { get; } =
            System.Threading.Channels.Channel.CreateUnbounded<GameEvent>(new UnboundedChannelOptions { SingleReader = true, SingleWriter = false });

        public string[] Prefixes { get; } = prefixes;

        public uint TickEvery { get; } = tickEvery;

        public string Client { get; } = client;

        public double LastTickTime { get; set; } = now;

        public bool Wants(string type) =>
            Prefixes.Length == 0 || Prefixes.Any(p => type.StartsWith(p, StringComparison.Ordinal));
    }

    private sealed class SceneRule(string id, string when, List<JsonNode> then, bool once)
    {
        public string Id { get; } = id;

        public string When { get; } = when;

        public List<JsonNode> Then { get; } = then;

        public bool Once { get; } = once;

        public bool Fired { get; set; }

        public bool LastValue { get; set; }

        public bool Broken { get; set; }

        public SceneRule Clone() => new(Id, When, Then.Select(n => n.DeepClone()).ToList(), Once)
        {
            Fired = Fired,
            LastValue = LastValue,
            Broken = Broken,
        };
    }

    private sealed class HistoryItem(ulong index, string author, string description, long timestampMs, WorldState before, WorldState after)
    {
        public ulong Index { get; } = index;

        public string Author { get; } = author;

        public string Description { get; } = description;

        public long TimestampMs { get; } = timestampMs;

        public WorldState Before { get; } = before;

        public WorldState After { get; } = after;

        public bool Undone { get; set; }
    }

    private sealed record WorldState(
        Dictionary<string, Entity> Entities,
        Dictionary<string, Value> Vars,
        Dictionary<string, Camera> Cameras,
        List<Objective> Objectives,
        List<SceneRule> Rules,
        string Outcome,
        ulong Step,
        double Time,
        double WorldYears,
        GameplayState Gameplay);
}
