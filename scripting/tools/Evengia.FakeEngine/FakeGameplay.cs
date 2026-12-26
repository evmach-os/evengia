using System.Globalization;
using System.Text.Json;
using System.Text.Json.Nodes;
using Evengia.Protocol.V1;
using Grpc.Core;
using static Evengia.FakeEngine.FakeValues;
using N = System.Numerics.Vector3;

namespace Evengia.FakeEngine;

/// <summary>
/// Jogabilidade do mundo falso (serviços do <c>gameplay.proto</c>): entrada, som, telas, física simples (corpos são
/// esferas sobre o plano <c>y = 0</c>), combate, itens, loja, necessidades, corrida, efeitos e comandos <c>jogo.*</c>.
/// As regras são fixas (<see cref="FakeRules"/>), porque a FakeEngine não lê a cena. Tudo avança com o passo da
/// simulação, sem relógio nem sorteio, e entra nos snapshots. As consultas e os comandos fora de "sob o lock" o pegam.
/// </summary>
internal sealed partial class FakeWorld
{
    public const uint MaxPlayers = 4;

    private const double BodyMass = 70.0;
    private const float Gravity = 9.81f;
    private const float GroundDrag = 5f;
    private const float WalkSpeed = 2.5f;
    private const int MaxEmittedParticles = 20_000;
    private const string PlayerId = "jogador";

    /// <summary>Efeitos que a FakeEngine conhece mas não simula: só ficam no log.</summary>
    private static readonly HashSet<string> s_loggedEffects = new(StringComparer.Ordinal)
    {
        "IniciarDialogo", "EncerrarDialogo", "IniciarRoteiro", "PararRoteiro", "Spawnar", "AtivarGatilho", "IrPara",
    };

    private static readonly HashSet<string> s_effects = new(s_loggedEffects, StringComparer.Ordinal)
    {
        "DefinirVar", "SomarVar", "ApagarVar", "DarItem", "TirarItem", "Evento", "Camera", "Cena", "Criar", "Remover",
        "Esconder", "Mostrar", "Mover", "Matar", "Dano", "Curar", "MostrarTela", "EsconderTela", "Checkpoint", "Vencer",
        "Perder", "Falar", "Animar", "Expressao", "Musica", "ConcluirObjetivo", "FalharObjetivo", "Acao", "TocarSom",
        "PararSom", "Atacar", "Ferir", "Equipar", "Empurrar", "Invulneravel", "Explodir", "Alertar", "Repor", "Largar",
        "EmitirParticulas", "Aquecer", "Emitir", "Deslizar", "Se",
    };

    private readonly SortedDictionary<uint, PlayerInput> _inputs = [];
    private GameplayState _play = new();
    private string? _checkpoint;

    private uint ParticleCount => (uint)(DemoParticles + _play.Emitted.Count);

    // ================================================================== montagem e passo

    /// <summary>Entidades e estado da jogabilidade de demonstração (sob o lock).</summary>
    private void ResetGameplay()
    {
        _play = new GameplayState();
        _checkpoint = null;

        var tower = NewEntity("torre1", "Torre de vigia", "prefab", At(2, 0, -6));
        tower.Tags.Add("torre");
        var enemy = NewEntity("inimigo1", "Bandido", "npc", At(7, 0, -6));
        enemy.Tags.Add("inimigo");
        enemy.Props["grupo"] = Of("bandidos");
        var lever = NewEntity("alavanca1", "Alavanca da forja", "asset", At(-5, 0, 1));
        lever.Tags.Add("alavanca");
        var gate = NewEntity("portao1", "Portão da forja", "prefab", At(-5, 0, 3));
        gate.Props["prefab"] = Of("portao");
        var rival = NewEntity(FakeRules.RivalId, "Corredor", "npc", At(-5, 0, -1));
        rival.Tags.Add("corredor");
        foreach (var e in new[] { tower, enemy, lever, gate, rival })
        {
            _entities[e.Id] = e;
        }

        _play.Fighters[PlayerId] = new Fighter("vila", 100, ["espada", "pistola"]);
        _play.Fighters[tower.Id] = new Fighter("vila", 100, ["torreta"]);
        _play.Fighters[enemy.Id] = new Fighter("bandidos", 100, ["espada"]);
        _play.Inventories[PlayerId] = new(StringComparer.Ordinal) { ["bala"] = 24, ["madeira"] = 4, ["moeda"] = 20, ["pedra"] = 6, ["pocao"] = 1 };
        _play.Needs[PlayerId] = [new NeedLevel("fome", "Fome", 100, 100, 10), new NeedLevel("sede", "Sede", 100, 100, 15)];
        _play.Race = new RaceRun(FakeRules.Race.CountdownS, [new RacerRun(PlayerId), new RacerRun(FakeRules.RivalId)]);
        foreach (var offer in FakeRules.Shop.Offers)
        {
            _play.Stock[offer.Item] = offer.Stock;
        }

        _play.Screens.Add("hud");
    }

    /// <summary>Antes de qualquer movimento do passo: guarda onde cada corpo estava, para medir a velocidade.</summary>
    private void BeginGameplayStep()
    {
        foreach (var e in _entities.Values)
        {
            if (HasBody(e))
            {
                MotionOf(e.Id).Before = Position(e);
            }
        }
    }

    private void StepGameplay()
    {
        var dt = (float)_dt;
        StepInput();
        foreach (var id in _play.Motions.Keys.Where(id => !_entities.ContainsKey(id)).ToList())
        {
            _play.Motions.Remove(id);
        }

        foreach (var (id, motion) in _play.Motions.ToList())
        {
            StepMotion(_entities[id], motion, dt);
        }

        foreach (var (id, fighter) in _play.Fighters)
        {
            StepFighter(id, fighter, dt);
        }

        foreach (var need in _play.Needs.Values.SelectMany(n => n))
        {
            need.Value = Math.Max(0f, need.Value - (need.PerMinute * dt / 60f));
        }

        StepParticles(dt);
        StepRace(dt);
        foreach (var (id, motion) in _play.Motions)
        {
            if (motion.Before is { } before)
            {
                motion.Measured = (Position(_entities[id]) - before) / dt;
            }
        }
    }

    private void StepMotion(Entity entity, Motion motion, float dt)
    {
        var p = Position(entity);
        if (motion.Slide is { } slide)
        {
            var left = slide.Left - dt;
            p = left <= 0f ? slide.To : p + ((slide.To - p) * (dt / slide.Left));
            motion.Slide = left <= 0f ? null : slide with { Left = left };
            Place(entity, p);
            return;
        }

        if (!HasBody(entity))
        {
            return;
        }

        if (motion.Route is { } route)
        {
            p = StepRoute(entity, motion, route, p, dt);
        }

        var v = motion.Velocity;
        if (p.Y > 0f || v.Y > 0f)
        {
            v.Y -= Gravity * dt;
        }

        p += v * dt;
        if (p.Y <= 0f)
        {
            p.Y = 0f;
            v.Y = 0f;
            v *= Math.Max(0f, 1f - (GroundDrag * dt));
            if (v.LengthSquared() < 1e-4f)
            {
                v = N.Zero;
            }
        }

        motion.Velocity = v;
        Place(entity, p);
    }

    private N StepRoute(Entity entity, Motion motion, Route route, N p, float dt)
    {
        if (!entity.Alive)
        {
            motion.Route = null;
            return p;
        }

        var goal = route.Point;
        if (route.Target.Length > 0)
        {
            if (!_entities.TryGetValue(route.Target, out var target))
            {
                motion.Route = null;
                Emit("nav.failed", entity.Id, route.Target, new Dictionary<string, Value> { ["motivo"] = Of("alvo_removido") });
                return p;
            }

            goal = Position(target);
        }

        var toGoal = Flat(goal - p);
        var distance = toGoal.Length();
        if (route.Waiting && distance <= route.Max)
        {
            return p;
        }

        if (distance <= route.Arrive)
        {
            if (route.Target.Length > 0)
            {
                motion.Route = route with { Waiting = true };
                return p;
            }

            motion.Route = null;
            Emit("nav.arrived", entity.Id, string.Empty, new Dictionary<string, Value> { ["destino"] = Of(Vec(goal)), ["distancia"] = Of(distance) });
            return p;
        }

        motion.Route = route with { Waiting = false };
        Face(entity, toGoal);
        return p + (toGoal / distance * Math.Min(route.Speed * WalkSpeed * dt, distance));
    }

    private void StepFighter(string id, Fighter fighter, float dt)
    {
        fighter.Cooldown = Math.Max(0f, fighter.Cooldown - dt);
        fighter.Invulnerable = Math.Max(0f, fighter.Invulnerable - dt);
        if (fighter.Reload <= 0f)
        {
            return;
        }

        fighter.Reload -= dt;
        if (fighter.Reload > 0f || !FakeRules.Weapons.TryGetValue(fighter.Weapon, out var weapon) || weapon.Magazine is not { } size)
        {
            return;
        }

        fighter.Reload = 0f;
        var missing = size - fighter.Rounds(weapon);
        var taken = weapon.Ammo is { } ammo ? (int)Math.Min(missing, ItemCount(id, ammo)) : missing;
        if (weapon.Ammo is { } item)
        {
            ChangeItem(id, item, -taken);
        }

        fighter.Magazines[weapon.Id] = fighter.Rounds(weapon) + taken;
        Emit("combat.reloaded", id, string.Empty, new Dictionary<string, Value> { ["arma"] = Of(weapon.Id), ["pente"] = Of(fighter.Rounds(weapon)) });
    }

    private void StepParticles(float dt)
    {
        for (var i = 0; i < _play.Emitted.Count; i++)
        {
            var particle = _play.Emitted[i];
            if (particle.Position.Y <= particle.Size)
            {
                continue;
            }

            var v = particle.Velocity - new N(0f, Gravity * dt, 0f);
            var p = particle.Position + (v * dt);
            _play.Emitted[i] = p.Y <= particle.Size
                ? particle with { Position = p with { Y = particle.Size }, Velocity = N.Zero }
                : particle with { Position = p, Velocity = v };
        }
    }

    private void StepRace(float dt)
    {
        var race = _play.Race;
        if (!race.Started || race.Racers.All(r => r.Finish is not null))
        {
            return;
        }

        if (race.Countdown > 0)
        {
            race.Countdown = Math.Max(0, race.Countdown - dt);
            if (race.Countdown <= 0)
            {
                Emit("race.start", FakeRules.Race.Id, FakeRules.Race.Id, null);
            }

            return;
        }

        race.Time += dt;
        var def = FakeRules.Race;
        foreach (var racer in race.Racers)
        {
            if (racer.Finish is not null || !_entities.TryGetValue(racer.Entity, out var entity) || !entity.Alive)
            {
                continue;
            }

            var point = def.Points[racer.Next];
            if (racer.Entity == FakeRules.RivalId)
            {
                var p = Position(entity);
                var to = Flat(new N(point.X - p.X, 0f, 0f));
                if (to.Length() > 0.01f)
                {
                    Face(entity, to);
                    Place(entity, p + (N.Normalize(to) * Math.Min(def.RivalSpeed * dt, to.Length())));
                }
            }

            if (Flat(Position(entity) - point).Length() > def.PointRadius)
            {
                continue;
            }

            racer.Next = (racer.Next + 1) % def.Points.Length;
            if (racer.Next != 1)
            {
                continue;
            }

            var lap = race.Time - racer.LapStart;
            racer.LapStart = race.Time;
            Emit("race.lap", racer.Entity, def.Id, new Dictionary<string, Value> { ["volta"] = Of(racer.Lap), ["tempo_s"] = Of(lap) });
            racer.BestLap = racer.BestLap is { } best ? Math.Min(best, lap) : lap;
            if (racer.Lap >= def.Laps)
            {
                racer.Finish = race.Time;
                var place = race.Racers.Count(r => r.Finish is not null);
                Emit("race.finish", racer.Entity, def.Id, new Dictionary<string, Value> { ["posicao"] = Of(place), ["tempo_s"] = Of(race.Time) });
                Log("info", "corrida", string.Create(CultureInfo.InvariantCulture, $"{racer.Entity} terminou \"{def.Id}\" em {race.Time:0.00} s"));
            }
            else
            {
                racer.Lap++;
            }
        }
    }

    // ================================================================== entrada

    public void SetInput(uint player, FakeInput input)
    {
        ArgumentNullException.ThrowIfNull(input);
        ArgumentOutOfRangeException.ThrowIfGreaterThanOrEqual(player, MaxPlayers);
        lock (_gate)
        {
            InputOf(player).Host = input;
            if (!_playing)
            {
                // Pausada não há passo para virar o quadro: a leitura já mostra a entrada nova.
                StepInput();
            }
        }
    }

    public InputState GetInput(uint player)
    {
        if (player >= MaxPlayers)
        {
            throw NotFound($"jogador {player} não existe (0 a {MaxPlayers - 1})");
        }

        lock (_gate)
        {
            var input = InputOf(player);
            var state = new InputState { Player = player, Frame = input.Frame };
            state.Keys.Add(input.Keys);
            state.MouseButtons.Add(input.Host.MouseButtons.Order(StringComparer.Ordinal));
            state.PadButtons.Add(input.Host.PadButtons.Order(StringComparer.Ordinal));
            state.PadAxes.Add(input.Host.PadAxes.ToDictionary(a => a.Key, a => a.Value));
            foreach (var (name, axis) in input.Actions)
            {
                var before = input.Before.GetValueOrDefault(name);
                state.Actions[name] = new ActionValue
                {
                    Value = axis.Length() > 0f ? 1f : 0f,
                    X = name == "andar" ? axis.X : 0f,
                    Y = name == "andar" ? axis.Y : 0f,
                    Pressed = axis != default && before == default,
                    Released = axis == default && before != default,
                };
            }

            return state;
        }
    }

    public static BindingList GetBindings()
    {
        var list = new BindingList();
        foreach (var b in FakeRules.Bindings)
        {
            var binding = new Binding { Action = b.Action, Description = b.Description };
            binding.Bindings.Add(b.Keys);
            binding.Bindings.Add(b.Buttons);
            list.Bindings.Add(binding);
        }

        return list;
    }

    private PlayerInput InputOf(uint player)
    {
        if (!_inputs.TryGetValue(player, out var input))
        {
            _inputs[player] = input = new PlayerInput();
        }

        return input;
    }

    /// <summary>Vira o quadro da entrada. No mundo de demonstração, o jogador 0 "aperta" o que o personagem faz.</summary>
    private void StepInput()
    {
        InputOf(0);
        foreach (var (player, input) in _inputs)
        {
            input.Frame++;
            input.Before = input.Actions;
            input.Keys = new SortedSet<string>(input.Host.Keys, StringComparer.Ordinal);
            if (player == 0 && _options.DemoWorld && _entities.TryGetValue(PlayerId, out var body))
            {
                input.Keys.Add(Math.Cos(0.4 * _time) >= 0 ? "d" : "a");
                if (_entities.TryGetValue("alavanca1", out var lever) && Distance(body, lever) < 1.2)
                {
                    input.Keys.Add("e");
                }
            }

            var actions = new SortedDictionary<string, System.Numerics.Vector2>(StringComparer.Ordinal);
            foreach (var b in FakeRules.Bindings.Where(b => b.Action != "andar"))
            {
                var on = b.Keys.Any(input.Keys.Contains) || b.Buttons.Any(n => input.Host.MouseButtons.Contains(n) || input.Host.PadButtons.Contains(n));
                actions[b.Action] = on ? System.Numerics.Vector2.UnitX : default;
            }

            float Key(string positive, string negative) => (input.Keys.Contains(positive) ? 1f : 0f) - (input.Keys.Contains(negative) ? 1f : 0f);
            float Axis(string name) => input.Host.PadAxes.TryGetValue(name, out var a) && Math.Abs(a) > 0.15f ? a : 0f;
            actions["andar"] = new(Math.Clamp(Key("d", "a") + Axis("lx"), -1f, 1f), Math.Clamp(Key("w", "s") + Axis("ly"), -1f, 1f));
            input.Actions = actions;
        }
    }

    // ================================================================== som e telas

    public void PlaySound(PlaySoundRequest request)
    {
        lock (_gate)
        {
            PlaySoundCore(request.Sound, request.Entity, request.Position, request.Volume, request.Pitch);
        }
    }

    private void PlaySoundCore(string sound, string entity, Vec3? point, float volume, float pitch)
    {
        if (string.IsNullOrWhiteSpace(sound))
        {
            throw Invalid("som vazio");
        }

        var position = entity.Length > 0 ? Find(entity).Transform.Translation : point;
        var loops = FakeRules.LoopingSounds.Contains(sound);
        var key = $"{entity}|{sound}";
        if (loops)
        {
            _play.Sounds.Add(key);
        }

        var data = new Dictionary<string, Value> { ["som"] = Of(sound), ["volume"] = Of(volume), ["tom"] = Of(pitch), ["repetir"] = Of(loops), ["chave"] = Of(key) };
        if (position is not null)
        {
            data["pos"] = Of(position);
        }

        Emit("audio.play", entity, string.Empty, data);
        Log("info", "som", $"toca \"{sound}\"{(entity.Length > 0 ? $" em {entity}" : string.Empty)}");
    }

    public void StopSound(StopSoundRequest request)
    {
        lock (_gate)
        {
            StopSoundCore(request.Sound, request.Entity);
        }
    }

    private void StopSoundCore(string sound, string entity)
    {
        if (string.IsNullOrWhiteSpace(sound))
        {
            throw Invalid("som vazio");
        }

        var key = $"{entity}|{sound}";
        _play.Sounds.Remove(key);
        Emit("audio.stop", entity, string.Empty, new Dictionary<string, Value> { ["chave"] = Of(key) });
    }

    public void SetMusic(string state)
    {
        lock (_gate)
        {
            SetMusicCore(state);
        }
    }

    private void SetMusicCore(string state)
    {
        var next = string.IsNullOrWhiteSpace(state) ? FakeRules.DefaultMusic : state;
        if (next == _play.Music)
        {
            return;
        }

        Emit("music.state", "regras", string.Empty, new Dictionary<string, Value> { ["estado"] = Of(next), ["anterior"] = Of(_play.Music) });
        _play.Music = next;
    }

    public void ShowScreen(UiRequest request)
    {
        lock (_gate)
        {
            ShowScreenCore(request.Screen, request.Data);
        }
    }

    private void ShowScreenCore(string screen, IEnumerable<KeyValuePair<string, Value>> fields)
    {
        CheckScreen(screen);
        _play.Screens.Add(screen);
        var data = new Dictionary<string, Value> { ["tela"] = Of(screen) };
        foreach (var (key, value) in fields)
        {
            data[key] = value;
        }

        Emit("ui.show", string.Empty, string.Empty, data);
    }

    public void HideScreen(string screen)
    {
        lock (_gate)
        {
            HideScreenCore(screen);
        }
    }

    private void HideScreenCore(string screen)
    {
        CheckScreen(screen);
        if (_play.Screens.Remove(screen))
        {
            Emit("ui.hide", string.Empty, string.Empty, new Dictionary<string, Value> { ["tela"] = Of(screen) });
        }
    }

    public UiScreens GetScreens()
    {
        lock (_gate)
        {
            var screens = new UiScreens();
            screens.Open.Add(_play.Screens);
            screens.Available.Add(FakeRules.Screens);
            return screens;
        }
    }

    private static void CheckScreen(string screen)
    {
        if (!FakeRules.Screens.Contains(screen))
        {
            throw NotFound($"tela \"{screen}\" não existe (há {string.Join(", ", FakeRules.Screens)})");
        }
    }

    // ================================================================== física

    public RaycastHit Raycast(RaycastRequest request)
    {
        if (request.Origin is null || request.Direction is null)
        {
            throw Invalid("raio sem origem ou direção");
        }

        var direction = Vec(request.Direction);
        if (!(direction.LengthSquared() > 1e-12f) || !(request.Distance > 0f) || !(request.Radius >= 0f))
        {
            throw Invalid("raio com direção zero, alcance não positivo ou raio negativo");
        }

        lock (_gate)
        {
            return Cast(Vec(request.Origin), N.Normalize(direction), request.Distance, request.Radius, request.Ignore);
        }
    }

    private RaycastHit Cast(N origin, N direction, float distance, float radius, ICollection<string> ignore)
    {
        var best = distance;
        Entity? entity = null;
        var ground = false;
        if (direction.Y < 0f && origin.Y >= radius && (origin.Y - radius) / -direction.Y <= best)
        {
            best = (origin.Y - radius) / -direction.Y;
            ground = true;
        }

        foreach (var e in _entities.Values)
        {
            if (!Solid(e) || ignore.Contains(e.Id))
            {
                continue;
            }

            var (center, size) = Sphere(e);
            var to = origin - center;
            var reach = size + radius;
            var c = to.LengthSquared() - (reach * reach);
            var b = N.Dot(to, direction);
            float t;
            if (c <= 0f)
            {
                t = 0f;
            }
            else
            {
                var d = (b * b) - c;
                if (b >= 0f || d < 0f)
                {
                    continue;
                }

                t = -b - MathF.Sqrt(d);
            }

            if (t < best || (t <= best && entity is null && !ground))
            {
                (best, entity, ground) = (t, e, false);
            }
        }

        if (entity is null && !ground)
        {
            return new RaycastHit();
        }

        var at = origin + (direction * best);
        var hit = new RaycastHit { Hit = true, Distance = best };
        if (entity is null)
        {
            hit.Point = V(at.X, 0f, at.Z);
            hit.Normal = V(0f, 1f, 0f);
            hit.Material = "terra";
            return hit;
        }

        var normal = at - Sphere(entity).Center;
        normal = normal.LengthSquared() > 1e-12f ? N.Normalize(normal) : -direction;
        hit.Entity = entity.Id;
        hit.Normal = Vec(normal);
        hit.Point = Vec(at - (normal * radius));
        hit.Material = HasBody(entity) ? "carne" : entity.Props.TryGetValue("material", out var m) && m.KindCase == Value.KindOneofCase.StringValue ? m.StringValue : string.Empty;
        return hit;
    }

    public EntityIds Overlap(OverlapRequest request)
    {
        if (request.Center is null || (!(request.Radius > 0f) && request.HalfExtents is null))
        {
            throw Invalid("a sobreposição precisa do centro e de um raio ou de meias dimensões");
        }

        lock (_gate)
        {
            var center = Vec(request.Center);
            var ids = new EntityIds();
            foreach (var e in _entities.Values)
            {
                if (!Solid(e) || (request.Tag.Length > 0 && !e.Tags.Contains(request.Tag)))
                {
                    continue;
                }

                var (c, size) = Sphere(e);
                var nearest = center;
                var reach = size;
                if (request.HalfExtents is { } half)
                {
                    var h = Vec(half);
                    nearest = N.Clamp(c, center - h, center + h);
                }
                else
                {
                    reach += request.Radius;
                }

                if (N.Distance(nearest, c) <= reach)
                {
                    ids.Ids.Add(e.Id);
                }
            }

            return ids;
        }
    }

    public BodyState GetBody(string id)
    {
        lock (_gate)
        {
            var entity = FindBody(id);
            return new BodyState { Velocity = Vec(MotionOf(id).Measured), Grounded = Grounded(entity) };
        }
    }

    public void ApplyImpulse(VectorRequest request)
    {
        if (request.Vector is null)
        {
            throw Invalid("impulso ausente");
        }

        lock (_gate)
        {
            FindBody(request.Entity);
            Push(request.Entity, Vec(request.Vector) / (float)BodyMass);
        }
    }

    public void SetVelocity(VectorRequest request)
    {
        if (request.Vector is null)
        {
            throw Invalid("velocidade ausente");
        }

        lock (_gate)
        {
            FindBody(request.Entity);
            var motion = MotionOf(request.Entity);
            motion.Velocity = Vec(request.Vector);
            motion.Measured = motion.Velocity;
        }
    }

    public void Teleport(MoveEntityRequest request)
    {
        if (request.Transform?.Translation is null)
        {
            throw Invalid("transform sem posição");
        }

        lock (_gate)
        {
            var entity = FindBody(request.Id);
            entity.Transform = request.Transform.Clone();
            entity.Transform.Rotation ??= new Quat { W = 1 };
            entity.Transform.Scale ??= V(1, 1, 1);
            ForgetMotion(entity.Id);
            Log("info", "física", $"\"{entity.Id}\" teleportada");
        }
    }

    private void Push(string id, N velocity)
    {
        var motion = MotionOf(id);
        motion.Velocity += velocity;
        motion.Measured += velocity;
    }

    private Motion MotionOf(string id)
    {
        if (!_play.Motions.TryGetValue(id, out var motion))
        {
            _play.Motions[id] = motion = new Motion();
        }

        return motion;
    }

    /// <summary>A entidade mudou de lugar por ordem de fora: larga rota, embalo e a medida de velocidade.</summary>
    private void ForgetMotion(string id) => _play.Motions.Remove(id);

    private Entity FindBody(string id)
    {
        var entity = Find(id);
        return HasBody(entity)
            ? entity
            : throw new RpcException(new Status(StatusCode.FailedPrecondition, $"a entidade \"{id}\" ({entity.Kind}) não tem corpo"));
    }

    private static bool Grounded(Entity entity) => entity.Transform.Translation.Y <= 0.001f;

    private static bool Solid(Entity e) => e.Alive && e.Kind is not ("trigger" or "spawn" or "marker" or "source" or "light" or "paint" or "camera");

    /// <summary>Esfera de colisão: 0,9 m nos corpos, 0,5 m no resto, apoiada na posição da entidade.</summary>
    private static (N Center, float Radius) Sphere(Entity e)
    {
        var radius = HasBody(e) ? 0.9f : 0.5f;
        return (Position(e) + new N(0f, radius, 0f), radius);
    }

    private static N Position(Entity e) => Vec(e.Transform.Translation);

    private static void Place(Entity e, N p) => e.Transform.Translation = Vec(p);

    private static N Flat(N v) => v with { Y = 0f };

    private static N Vec(Vec3 v) => new(v.X, v.Y, v.Z);

    private static Vec3 Vec(N v) => V(v.X, v.Y, v.Z);

    /// <summary>Vira a frente (-Z) da entidade para a direção, só na horizontal.</summary>
    private static void Face(Entity e, N direction)
    {
        if (Flat(direction).LengthSquared() < 1e-8f)
        {
            return;
        }

        var half = MathF.Atan2(-direction.X, -direction.Z) / 2f;
        e.Transform.Rotation = new Quat { Y = MathF.Sin(half), W = MathF.Cos(half) };
    }

    private static N Forward(Entity e)
    {
        var q = e.Transform.Rotation;
        return N.Transform(-N.UnitZ, new System.Numerics.Quaternion(q.X, q.Y, q.Z, q.W));
    }

    private List<(uint Id, Vec3 Position, float Temperature, int Material)> ParticleSet()
    {
        var list = DemoParticleSet(_time).Select(p => p with { Temperature = p.Temperature + _play.DemoHeat[p.Id] }).ToList();
        foreach (var p in _play.Emitted)
        {
            list.Add(((uint)list.Count, Vec(p.Position), p.Temperature, p.Material));
        }

        return list;
    }

    // ================================================================== animação e ações nomeadas

    public void PlayAnimation(PlayAnimationRequest request)
    {
        lock (_gate)
        {
            Animate(request.Entity, request.Clip, request.Weight, request.Speed, request.Loop);
        }
    }

    private void Animate(string id, string clip, float weight, float speed, bool loop)
    {
        var entity = FindBody(id);
        if (string.IsNullOrWhiteSpace(clip))
        {
            throw Invalid("clipe vazio");
        }

        entity.Props["animacao"] = Of(clip);
        Emit("anim.play", id, string.Empty, new Dictionary<string, Value> { ["clipe"] = Of(clip), ["peso"] = Of(weight), ["velocidade"] = Of(speed), ["repetir"] = Of(loop) });
    }

    /// <summary>Recusa a ação mal formada antes de registrá-la.</summary>
    private void CheckAction(ActionRequest request)
    {
        if (request.Action != "andar_ate")
        {
            return;
        }

        if (!request.Params.ContainsKey("destino") && !request.Params.ContainsKey("alvo") && !request.Params.ContainsKey("parar"))
        {
            throw Invalid("'andar_ate' precisa do parâmetro 'destino' (vec3) ou 'alvo' (entidade); 'parar' = true para");
        }

        if (request.Params.TryGetValue("alvo", out var target))
        {
            Find(target.StringValue);
        }
    }

    /// <summary>Ações nomeadas com efeito no mundo falso, além de <c>andar</c>.</summary>
    private void PerformAction(Entity entity, ActionRequest request)
    {
        switch (request.Action)
        {
            case "andar_ate":
                Walk(entity, request.Params);
                break;
            case "olhar" when request.Params.TryGetValue("alvo", out var target):
                Face(entity, Position(Find(target.StringValue)) - Position(entity));
                break;
            case "olhar" when request.Params.TryGetValue("ponto", out var point) && point.Vec3Value is { } p:
                Face(entity, Vec(p) - Position(entity));
                break;
            case "pular" when request.Value > 0f && HasBody(entity) && Grounded(entity):
                Push(entity.Id, new N(0f, 5f, 0f));
                break;
            case "atacar" when request.Value > 0f:
                if (Attack(entity.Id, string.Empty) is { } refused)
                {
                    Log("info", "combate", $"{entity.Id} não atacou: {refused}");
                }

                break;
        }
    }

    private void Walk(Entity entity, IDictionary<string, Value> p)
    {
        var motion = MotionOf(entity.Id);
        if (p.TryGetValue("parar", out var stop) && IsTruthy(stop))
        {
            if (motion.Route is not null)
            {
                motion.Route = null;
                Emit("nav.stopped", entity.Id, string.Empty, null);
            }

            return;
        }

        float Number(string key, float fallback) => p.TryGetValue(key, out var v) && AsNumber(v) is { } n ? (float)n : fallback;
        var follow = p.TryGetValue("seguir", out var f) && IsTruthy(f);
        var target = p.TryGetValue("alvo", out var t) ? t.StringValue : string.Empty;
        var goal = p.TryGetValue("destino", out var d) && d.Vec3Value is { } v3 ? Vec(v3) : Position(Find(target));
        var speed = Number("velocidade", 1f);
        speed = speed > 0f ? Math.Clamp(speed, 0.1f, 4f) : 1f;
        if (follow && target.Length > 0)
        {
            var min = Math.Max(0.3f, Number("distancia", 2f));
            motion.Route = new Route(N.Zero, target, min, Math.Max(min + 0.5f, Number("max_distancia", min + 2f)), speed);
        }
        else
        {
            var arrive = Number("distancia", 0f);
            motion.Route = new Route(goal, string.Empty, arrive > 0f ? arrive : 0.4f, 0f, speed);
        }

        Emit("nav.started", entity.Id, string.Empty, new Dictionary<string, Value> { ["destino"] = Of(Vec(goal)) });
    }

    // ================================================================== combate

    public CombatState GetCombat(string id)
    {
        lock (_gate)
        {
            var entity = Find(id);
            var fighter = _play.Fighters.GetValueOrDefault(id)
                          ?? throw new RpcException(new Status(StatusCode.FailedPrecondition, $"a entidade \"{id}\" não é combatente"));
            var weapon = FakeRules.Weapons.GetValueOrDefault(fighter.Weapon);
            var state = new CombatState
            {
                Entity = id,
                Health = (float)entity.Health,
                MaxHealth = fighter.MaxHealth,
                Weapon = fighter.Weapon,
                WeaponName = weapon?.Name ?? string.Empty,
                Magazine = weapon?.Magazine is null ? -1 : fighter.Rounds(weapon),
                Reserve = weapon?.Ammo is { } ammo ? (int)ItemCount(id, ammo) : -1,
                Reload = weapon is not null && fighter.Reload > 0f ? 1f - (fighter.Reload / weapon.ReloadS) : -1f,
                Invulnerable = fighter.Invulnerable > 0f,
            };
            state.Weapons.Add(fighter.Weapons);
            return state;
        }
    }

    /// <summary>Ataca; devolve o motivo se não deu.</summary>
    private string? Attack(string id, string targetId)
    {
        var entity = Find(id);
        if (!entity.Alive)
        {
            return $"\"{id}\" está morto";
        }

        if (_play.Fighters.GetValueOrDefault(id) is not { } fighter || !FakeRules.Weapons.TryGetValue(fighter.Weapon, out var weapon))
        {
            return $"\"{id}\" não tem arma empunhada";
        }

        if (targetId.Length > 0 && (!_entities.TryGetValue(targetId, out var aimed) || !aimed.Alive))
        {
            return $"o alvo \"{targetId}\" não existe ou está morto";
        }

        if (fighter.Reload > 0f)
        {
            return "está recarregando";
        }

        if (fighter.Cooldown > 0f)
        {
            return "a arma ainda não está pronta";
        }

        if (weapon.Magazine is not null && fighter.Rounds(weapon) <= 0)
        {
            Emit("combat.dry", id, string.Empty, new Dictionary<string, Value> { ["arma"] = Of(weapon.Id) });
            return Reload(id) is { } why ? $"pente vazio e {why}" : "pente vazio: recarregando";
        }

        var origin = Sphere(entity).Center;
        var direction = Forward(entity);
        if (targetId.Length > 0)
        {
            var to = Sphere(_entities[targetId]).Center - origin;
            direction = to.LengthSquared() > 1e-8f ? N.Normalize(to) : direction;
            Face(entity, to);
        }

        fighter.Cooldown = weapon.CooldownS;
        if (weapon.Magazine is not null)
        {
            fighter.Magazines[weapon.Id] = fighter.Rounds(weapon) - 1;
        }

        Emit("combat.attack", id, targetId, new Dictionary<string, Value>
        {
            ["arma"] = Of(weapon.Id),
            ["pente"] = Of(weapon.Magazine is null ? -1 : fighter.Rounds(weapon)),
            ["ponto"] = Of(Vec(origin)),
            ["direcao"] = Of(Vec(direction)),
        });
        PlaySoundCore(weapon.Sound, id, null, 1f, 1f);
        var hit = Cast(origin, direction, weapon.Range, weapon.Magazine is null ? 0.4f : 0f, [id]);
        if (hit.Entity.Length > 0)
        {
            if (Hurt(hit.Entity, weapon.Damage, weapon.DamageType, id))
            {
                Emit("combat.hit", id, hit.Entity, new Dictionary<string, Value>
                {
                    ["arma"] = Of(weapon.Id),
                    ["dano"] = Of(weapon.Damage),
                    ["tipo"] = Of(weapon.DamageType),
                    ["ponto"] = Of(hit.Point),
                    ["vida"] = Of(_entities[hit.Entity].Health),
                });
            }
        }

        return null;
    }

    /// <summary>Começa a recarga; devolve o motivo se não deu.</summary>
    private string? Reload(string id)
    {
        Find(id);
        if (_play.Fighters.GetValueOrDefault(id) is not { } fighter || !FakeRules.Weapons.TryGetValue(fighter.Weapon, out var weapon))
        {
            return $"\"{id}\" não tem arma empunhada";
        }

        if (weapon.Magazine is not { } size)
        {
            return $"{weapon.Name} não usa munição";
        }

        if (fighter.Reload > 0f)
        {
            return "já está recarregando";
        }

        if (fighter.Rounds(weapon) >= size)
        {
            return "o pente está cheio";
        }

        if (weapon.Ammo is { } ammo && ItemCount(id, ammo) == 0)
        {
            return "sem munição na reserva";
        }

        fighter.Reload = weapon.ReloadS;
        Emit("combat.reload", id, string.Empty, new Dictionary<string, Value> { ["arma"] = Of(weapon.Id), ["segundos"] = Of(weapon.ReloadS) });
        return null;
    }

    private string? Equip(string id, string weapon)
    {
        Find(id);
        if (!FakeRules.Weapons.ContainsKey(weapon))
        {
            return $"arma \"{weapon}\" não existe (há {string.Join(", ", FakeRules.Weapons.Keys)})";
        }

        if (!_play.Fighters.TryGetValue(id, out var fighter))
        {
            _play.Fighters[id] = fighter = new Fighter(id, 100, []);
        }

        if (!fighter.Weapons.Contains(weapon))
        {
            fighter.Weapons.Add(weapon);
        }

        if (fighter.Weapon != weapon)
        {
            fighter.Weapon = weapon;
            fighter.Reload = 0f;
            Emit("combat.equip", id, string.Empty, new Dictionary<string, Value> { ["arma"] = Of(weapon) });
        }

        return null;
    }

    /// <summary>Dano com autor: respeita equipe e invulnerabilidade. Falso = não feriu.</summary>
    private bool Hurt(string id, float amount, string type, string author)
    {
        var fighter = _play.Fighters.GetValueOrDefault(id);
        if (fighter is not null
            && (fighter.Invulnerable > 0f
                || (author.Length > 0 && author != id && _play.Fighters.TryGetValue(author, out var by) && by.Team == fighter.Team)))
        {
            return false;
        }

        return ChangeHealth(id, -amount, type);
    }

    /// <summary>Soma vida e trata a morte. Falso = não é um ser vivo.</summary>
    private bool ChangeHealth(string id, float amount, string cause)
    {
        var entity = Find(id);
        if (!entity.Alive || (!HasBody(entity) && !_play.Fighters.ContainsKey(id)))
        {
            return false;
        }

        entity.Health = Math.Clamp(entity.Health + amount, 0.0, _play.Fighters.GetValueOrDefault(id)?.MaxHealth ?? 100.0);
        if (entity.Health > 0.0)
        {
            return true;
        }

        entity.Alive = false;
        Emit("entity.died", id, string.Empty, new Dictionary<string, Value> { ["causa"] = Of(cause) });
        Log("info", "combate", $"\"{id}\" morreu ({cause})");
        return true;
    }

    private void Explode(N center, JsonObject? def)
    {
        var radius = Number(def, "raio", 3f);
        var damage = Number(def, "dano", 50f);
        var push = Number(def, "empurrao", 8f);
        if (!(radius > 0f))
        {
            throw Invalid("Explodir: o raio precisa ser positivo");
        }

        foreach (var e in _entities.Values.Where(Solid).ToList())
        {
            var away = Sphere(e).Center - center;
            var distance = away.Length();
            if (distance > radius)
            {
                continue;
            }

            var share = 1f - (distance / radius);
            Hurt(e.Id, damage * share, OptionalText(def, "tipo_dano", "explosao"), string.Empty);
            if (HasBody(e))
            {
                Push(e.Id, (distance > 1e-4f ? away / distance : N.UnitY) * (push * share));
            }
        }

        var heat = Number(def, "calor", 0f);
        if (heat != 0f)
        {
            HeatParticles(p => N.Distance(p, center) <= radius, heat);
        }

        if (OptionalText(def, "som") is { Length: > 0 } sound)
        {
            PlaySoundCore(sound, string.Empty, Vec(center), 1f, 1f);
        }
    }

    // ================================================================== itens, loja, necessidades e corrida

    public Inventory GetInventory(string id)
    {
        lock (_gate)
        {
            Find(id);
            var inventory = new Inventory();
            if (_play.Inventories.TryGetValue(id, out var items))
            {
                inventory.Items.Add(items.Select(i => new ItemStack { Item = i.Key, Count = i.Value }));
            }

            return inventory;
        }
    }

    private uint ItemCount(string id, string item) =>
        _play.Inventories.TryGetValue(id, out var items) ? items.GetValueOrDefault(item) : 0;

    /// <summary>Soma ou tira itens (até o que houver) e avisa com <c>inventory.changed</c>. Devolve o novo total.</summary>
    private uint ChangeItem(string id, string item, long delta)
    {
        if (string.IsNullOrWhiteSpace(item))
        {
            throw Invalid("item vazio");
        }

        if (!_play.Inventories.TryGetValue(id, out var items))
        {
            _play.Inventories[id] = items = new(StringComparer.Ordinal);
        }

        var before = items.GetValueOrDefault(item);
        var total = (uint)Math.Clamp(before + delta, 0L, uint.MaxValue);
        if (total == before)
        {
            return total;
        }

        if (total == 0)
        {
            items.Remove(item);
        }
        else
        {
            items[item] = total;
        }

        Emit("inventory.changed", id, string.Empty, new Dictionary<string, Value> { ["item"] = Of(item), ["delta"] = Of((long)total - before), ["total"] = Of(total) });
        return total;
    }

    public RecipeList GetRecipes(string id)
    {
        lock (_gate)
        {
            Find(id);
            var list = new RecipeList();
            foreach (var recipe in FakeRules.Recipes.Values)
            {
                var why = WhyNotCraft(id, recipe);
                list.Recipes.Add(new Recipe { Id = recipe.Id, Name = recipe.Name, Available = why is null, Reason = why ?? string.Empty });
            }

            return list;
        }
    }

    private string? WhyNotCraft(string id, FakeRecipe recipe) =>
        recipe.Station is { } station && (!_entities.TryGetValue(station, out var at) || Distance(Find(id), at) > 3.0)
            ? $"precisa estar perto de \"{station}\""
            : WhyNotSpend(id, recipe.Costs);

    private string? WhyNotSpend(string id, IReadOnlyList<FakeCost> costs)
    {
        foreach (var cost in costs)
        {
            if (ItemCount(id, cost.Item) < cost.Count)
            {
                return $"falta {cost.Item} ({ItemCount(id, cost.Item)} de {cost.Count})";
            }
        }

        return null;
    }

    private void Spend(string id, IReadOnlyList<FakeCost> costs)
    {
        foreach (var cost in costs)
        {
            ChangeItem(id, cost.Item, -cost.Count);
        }
    }

    public Shop GetShop(ShopRequest request)
    {
        lock (_gate)
        {
            var def = FakeRules.Shop;
            if (request.Shop != def.Id)
            {
                throw NotFound($"loja \"{request.Shop}\" não existe (há {def.Id})");
            }

            Find(request.Buyer);
            var shop = new Shop { Id = def.Id, Name = def.Name, Balance = ItemCount(request.Buyer, def.Money) };
            shop.Offers.Add(def.Offers.Select(o => new Offer { Item = o.Item, Name = o.Name, Buy = o.Buy ?? -1, Sell = o.Sell ?? -1, Stock = _play.Stock[o.Item] ?? -1 }));
            return shop;
        }
    }

    private string? Trade(string who, IDictionary<string, Value> data, bool buying)
    {
        var def = FakeRules.Shop;
        var shop = TextOf(data, "loja");
        if (shop != def.Id)
        {
            return $"loja \"{shop}\" não existe";
        }

        var item = TextOf(data, "item");
        var count = data.TryGetValue("quantidade", out var q) ? (long)(AsNumber(q) ?? 0) : 1;
        if (count is <= 0 or > 1_000_000)
        {
            return "quantidade inválida";
        }

        var offer = def.Offers.FirstOrDefault(o => o.Item == item);
        if ((buying ? offer?.Buy : offer?.Sell) is not { } price)
        {
            return buying ? $"a loja não vende \"{item}\"" : $"a loja não compra \"{item}\"";
        }

        var stock = _play.Stock[item];
        if (buying)
        {
            if (stock is { } left && left < count)
            {
                return $"só há {left} de \"{item}\" no estoque";
            }

            if (ItemCount(who, def.Money) < price * count)
            {
                return $"falta dinheiro ({ItemCount(who, def.Money)} de {price * count})";
            }
        }
        else if (ItemCount(who, item) < count)
        {
            return $"não tem {count} de \"{item}\"";
        }

        var sign = buying ? 1 : -1;
        ChangeItem(who, def.Money, -sign * price * count);
        ChangeItem(who, item, sign * count);
        if (stock is { } n)
        {
            _play.Stock[item] = (int)(n - (sign * count));
        }

        Emit("shop.trade", who, shop, new Dictionary<string, Value> { ["item"] = Of(item), ["quantidade"] = Of(count), ["preco"] = Of(sign * price * count) });

        return null;
    }

    private string? UseItem(string id, string item)
    {
        if (ItemCount(id, item) == 0)
        {
            return $"não tem \"{item}\"";
        }

        switch (item)
        {
            case "pocao":
                ChangeHealth(id, 40f, "pocao");
                break;
            case "racao":
                RestoreNeed(id, "fome", 40f);
                break;
            case "cantil":
                RestoreNeed(id, "sede", 50f);
                break;
            default:
                return $"\"{item}\" não tem uso";
        }

        ChangeItem(id, item, -1);
        Emit("item.used", id, string.Empty, new Dictionary<string, Value> { ["item"] = Of(item) });
        return null;
    }

    private (string? Error, string Id) Build(string id, IDictionary<string, Value> data)
    {
        var name = TextOf(data, "construcao");
        if (!FakeRules.Constructions.TryGetValue(name, out var def))
        {
            return ($"construção \"{name}\" não existe (há {string.Join(", ", FakeRules.Constructions.Keys)})", string.Empty);
        }

        if (!data.TryGetValue("ponto", out var point) || point.Vec3Value is not { } p)
        {
            return ("falta o ponto (vec3)", string.Empty);
        }

        var at = Vec(p);
        if (Flat(at - Position(Find(id))).Length() > 4f)
        {
            return ("longe demais", string.Empty);
        }

        if (_entities.Values.FirstOrDefault(e => Solid(e) && e.Id != id && Flat(Position(e) - at).Length() < 1f) is { } blocker)
        {
            return ($"o lugar está ocupado por \"{blocker.Id}\"", string.Empty);
        }

        if (WhyNotSpend(id, def.Costs) is { } why)
        {
            return (why, string.Empty);
        }

        Spend(id, def.Costs);
        var built = UniqueId(def.Id);
        var entity = NewEntity(built, def.Name, "prefab", At(at.X, at.Y, at.Z));
        var half = (data.TryGetValue("guinada", out var yaw) ? (float)(AsNumber(yaw) ?? 0) : 0f) * MathF.PI / 360f;
        entity.Transform.Rotation = new Quat { Y = MathF.Sin(half), W = MathF.Cos(half) };
        entity.Tags.Add("construcao");
        _entities[built] = entity;
        Emit("entity.spawned", built, string.Empty, new Dictionary<string, Value> { ["origem"] = Of(id) });
        return (null, built);
    }

    public NeedList GetNeeds(string id)
    {
        lock (_gate)
        {
            Find(id);
            var list = new NeedList();
            if (_play.Needs.TryGetValue(id, out var needs))
            {
                list.Needs.Add(needs.Select(n => new Need { Id = n.Id, Name = n.Name, Value = n.Value, Max = n.Max }));
            }

            return list;
        }
    }

    private void RestoreNeed(string id, string need, float amount)
    {
        var level = _play.Needs.GetValueOrDefault(id)?.FirstOrDefault(n => n.Id == need) ?? throw NotFound($"\"{id}\" não tem a necessidade \"{need}\"");
        level.Value = Math.Clamp(level.Value + amount, 0f, level.Max);
    }

    public Race GetRace(string id)
    {
        var def = FakeRules.Race;
        if (id != def.Id)
        {
            throw NotFound($"corrida \"{id}\" não existe (há {def.Id})");
        }

        lock (_gate)
        {
            var run = _play.Race;
            if (!run.Started)
            {
                throw NotFound($"a corrida \"{id}\" ainda não largou");
            }

            var race = new Race { Id = def.Id, Laps = def.Laps, CountdownS = run.Countdown, TimeS = run.Time };
            float ToNext(RacerRun r) => _entities.TryGetValue(r.Entity, out var e) ? Flat(Position(e) - def.Points[r.Next]).Length() : float.MaxValue;
            var order = run.Racers
                .OrderBy(r => r.Finish ?? double.MaxValue)
                .ThenByDescending(r => r.Lap)
                .ThenByDescending(r => r.Next == 0 ? def.Points.Length : r.Next)
                .ThenBy(ToNext)
                .ThenBy(r => r.Entity, StringComparer.Ordinal);
            foreach (var r in order)
            {
                race.Racers.Add(new Racer { Entity = r.Entity, Place = (uint)race.Racers.Count + 1, Lap = r.Lap, NextPoint = (uint)r.Next, BestLapS = r.BestLap ?? -1, FinishS = r.Finish ?? -1 });
            }

            return race;
        }
    }

    private string? StartRace(string id)
    {
        if (id != FakeRules.Race.Id)
        {
            return $"corrida \"{id}\" não existe (há {FakeRules.Race.Id})";
        }

        _play.Race = new RaceRun(FakeRules.Race.CountdownS, _play.Race.Racers.Select(r => new RacerRun(r.Entity)).ToList()) { Started = true };
        Log("info", "corrida", $"\"{id}\": contagem regressiva");
        return null;
    }

    // ================================================================== comandos

    public CommandReply Command(CommandRequest request)
    {
        lock (_gate)
        {
            try
            {
                var (error, value) = CommandCore(request);
                Log("info", "comandos", $"{request.Command} de \"{request.Source}\"{(error is null ? string.Empty : $" recusado: {error}")}");
                return error is null
                    ? new CommandReply { Ok = true, Value = Of(value) }
                    : new CommandReply { Error = error };
            }
            catch (RpcException ex)
            {
                return new CommandReply { Error = ex.Status.Detail };
            }
        }
    }

    private (string? Error, object? Value) CommandCore(CommandRequest request)
    {
        var (source, target, data) = (request.Source, request.Target, request.Data);
        (string?, object?) Done(string? error) => (error, error is null ? true : null);
        switch (request.Command)
        {
            case "jogo.atacar":
                // Como no núcleo, o comando só faz o pedido; se a arma não dispara, a resposta continua sendo aceite.
                if (Attack(source, target) is { } held)
                {
                    Log("info", "combate", $"{source} não atacou: {held}");
                }

                return Done(null);
            case "jogo.recarregar":
                return (null, Reload(source) is null);
            case "jogo.equipar":
                return Done(Equip(source, TextOf(data, "arma")));
            case "jogo.dar_item":
                Find(target);
                return (null, ChangeItem(target, TextOf(data, "item"), data.TryGetValue("quantidade", out var q) ? (long)(AsNumber(q) ?? 0) : 1));
            case "jogo.usar_item":
                Find(source);
                return Done(UseItem(source, TextOf(data, "item")));
            case "jogo.fabricar":
                {
                    Find(source);
                    if (!FakeRules.Recipes.TryGetValue(TextOf(data, "receita"), out var recipe))
                    {
                        return ($"receita \"{TextOf(data, "receita")}\" não existe", null);
                    }

                    if (WhyNotCraft(source, recipe) is { } why)
                    {
                        return (why, null);
                    }

                    Spend(source, recipe.Costs);
                    ChangeItem(source, recipe.Makes.Item, recipe.Makes.Count);
                    Emit("craft.done", source, string.Empty, new Dictionary<string, Value> { ["receita"] = Of(recipe.Id) });
                    return Done(null);
                }

            case "jogo.comprar" or "jogo.vender":
                Find(source);
                return Done(Trade(source, data, request.Command == "jogo.comprar"));
            case "jogo.construir":
                {
                    var (error, id) = Build(source, data);
                    return (error, id);
                }

            case "jogo.largar":
                return Done(StartRace(TextOf(data, "corrida")));
            case "jogo.interagir":
                return Interact(source, TextOf(data, "interacao", target));
            case "jogo.objetivo":
                if (ObjectiveStatusCore(target).Length == 0)
                {
                    return ($"objetivo \"{target}\" não existe", null);
                }

                SetObjective(target, TextOf(data, "status") == "failed" ? "failed" : "done");
                return Done(null);
            case "jogo.checkpoint":
                SaveCheckpoint(target);
                return Done(null);
            case "jogo.respawn":
                return (null, Respawn());
            case "jogo.dialogo" or "jogo.roteiro" or "jogo.parar_roteiro":
                return ($"\"{target}\" não existe: a FakeEngine não tem diálogos nem roteiros", null);
            case "jogo.escolher" or "jogo.avancar_dialogo":
                return ("não há diálogo ativo", null);
            default:
                return ($"comando de jogo desconhecido '{request.Command}'", null);
        }
    }

    private (string? Error, object? Value) Interact(string actor, string interaction)
    {
        var who = Find(actor);
        if (interaction != "alavanca")
        {
            return ($"interação \"{interaction}\" não existe (há alavanca)", null);
        }

        if (!_entities.TryGetValue("alavanca1", out var lever) || Distance(who, lever) > 2.0)
        {
            return ("a alavanca está longe", null);
        }

        Emit("interaction", actor, lever.Id, new Dictionary<string, Value> { ["interacao"] = Of(interaction) });
        return (null, lever.Id);
    }

    private void SaveCheckpoint(string id)
    {
        if (string.IsNullOrWhiteSpace(id) || id.IndexOfAny(Path.GetInvalidFileNameChars()) >= 0)
        {
            throw Invalid($"id de checkpoint inválido \"{id}\"");
        }

        SaveSnapshotCore($"checkpoint_{id}");
        _checkpoint = id;
    }

    private string Respawn()
    {
        if (_checkpoint is { } id && _snapshots.TryGetValue($"checkpoint_{id}", out var saved))
        {
            Restore(saved.State, includeTime: true);
            return id;
        }

        var player = Find(PlayerId);
        player.Alive = true;
        player.Health = _play.Fighters[PlayerId].MaxHealth;
        player.Transform = At(0, 0, 0);
        ForgetMotion(PlayerId);
        return string.Empty;
    }

    // ================================================================== efeitos

    public void RunEffects(EffectsRequest request)
    {
        JsonArray effects;
        try
        {
            effects = JsonNode.Parse(request.Json) as JsonArray ?? throw Invalid("esperada uma lista JSON de efeitos");
        }
        catch (JsonException ex)
        {
            throw Invalid($"JSON de efeitos inválido na linha {ex.LineNumber + 1}, posição {ex.BytePositionInLine + 1}");
        }

        lock (_gate)
        {
            var before = Capture();
            try
            {
                foreach (var effect in effects)
                {
                    RunEffect(effect, new EffectContext(request.Actor, request.Target));
                }
            }
            catch (RpcException)
            {
                Restore(before, includeTime: false);
                throw;
            }
            catch (Exception ex) when (ex is InvalidOperationException or FormatException)
            {
                Restore(before, includeTime: false);
                throw Invalid($"campo de efeito com o tipo errado: {ex.Message}");
            }
        }

        Changed?.Invoke();
    }

    private static bool IsEffect(string variant) => s_effects.Contains(variant);

    /// <summary>Roda um efeito no formato de <c>game::Effect</c> (sob o lock).</summary>
    private void RunEffect(JsonNode? node, EffectContext context)
    {
        var (variant, fields) = Variant(node);
        if (!IsEffect(variant))
        {
            throw Invalid($"efeito desconhecido '{variant}'");
        }

        string Text(string key) => OptionalText(fields, key) is { Length: > 0 } s ? s : throw Invalid($"{variant}: campo \"{key}\" ausente ou vazio");
        string Who(string key = "entidade")
        {
            var name = OptionalText(fields, key, "@ator");
            var id = name switch
            {
                "@ator" => context.Actor,
                "@alvo" => context.Target,
                "@jogador" => PlayerId,
                _ => name,
            };
            return id.Length > 0 ? id : throw Invalid($"{variant}: \"{name}\" não aponta para ninguém nesta chamada");
        }

        string WhoOrNone(string key) => OptionalText(fields, key).Length > 0 ? Who(key) : string.Empty;
        N Point(string key) => Vec3Of(fields?[key]) is { } p ? Vec(p) : throw Invalid($"{variant}: campo \"{key}\" ausente ou inválido");
        float Amount(string key) => fields?[key] is JsonValue ? Number(fields, key, 0f) : throw Invalid($"{variant}: campo \"{key}\" ausente");
        void Check(string? refused)
        {
            if (refused is not null)
            {
                Log("info", "efeitos", $"{variant}: {refused}");
            }
        }

        switch (variant)
        {
            case "DefinirVar" or "SomarVar" or "ApagarVar":
                InterpretCore(variant, fields, out _);
                break;
            case "DarItem" or "TirarItem":
                {
                    var id = Find(Who()).Id;
                    var count = (long)Number(fields, "quantidade", 1f);
                    ChangeItem(id, Text("item"), variant == "DarItem" ? count : -count);
                    break;
                }

            case "Evento":
                {
                    var type = Text("tipo");
                    Emit(type.Contains('.', StringComparison.Ordinal) ? type : $"game.{type}", OptionalText(fields, "origem").Length > 0 ? Who("origem") : context.Actor, WhoOrNone("alvo"), Data(fields?["dados"]));
                    break;
                }

            case "Falar":
                Emit("dialog.line", Who("falante"), WhoOrNone("ouvinte"), new Dictionary<string, Value> { ["text"] = Of(Text("texto")), ["duration_s"] = Of(Number(fields, "duracao_s", 0f)) });
                break;
            case "Camera":
                {
                    var id = Text("id");
                    if (!_cameras.ContainsKey(id))
                    {
                        throw NotFound($"câmera \"{id}\" não existe");
                    }

                    foreach (var c in _cameras.Values)
                    {
                        c.Active = c.Id == id;
                    }

                    break;
                }

            case "Cena":
                {
                    var (op, opFields) = Variant(fields?["op"]);
                    InterpretCore(op, opFields, out var description);
                    Log("info", "cena", $"efeito: {description}");
                    break;
                }

            case "Criar":
                Create(Text("id"), fields!, Point("ponto"), context);
                break;
            case "Remover":
                _entities.Remove(Find(Who()).Id);
                break;
            case "Esconder":
                {
                    var entity = Find(Who());
                    _entities.Remove(entity.Id);
                    _play.Hidden[entity.Id] = entity;
                    break;
                }

            case "Mostrar":
                {
                    var id = Who();
                    if (_play.Hidden.Remove(id, out var entity))
                    {
                        _entities[id] = entity;
                    }
                    else
                    {
                        Find(id);
                    }

                    break;
                }

            case "Mover":
                {
                    var entity = Find(Who());
                    Place(entity, Point("ponto"));
                    ForgetMotion(entity.Id);
                    break;
                }

            case "Deslizar":
                {
                    var seconds = Amount("segundos");
                    var entity = Find(Who());
                    if (seconds > 0f)
                    {
                        MotionOf(entity.Id).Slide = new Slide(Point("ponto"), seconds);
                    }
                    else
                    {
                        Place(entity, Point("ponto"));
                    }

                    break;
                }

            case "Matar":
                ChangeHealth(Who(), float.NegativeInfinity, "efeito");
                break;
            case "Dano":
                ChangeHealth(Who(), -Amount("quantidade"), "dano");
                break;
            case "Curar":
                ChangeHealth(Who(), Amount("quantidade"), "cura");
                break;
            case "Ferir":
                Hurt(Find(Who()).Id, Amount("quantidade"), OptionalText(fields, "tipo", "fisico"), WhoOrNone("autor"));
                break;
            case "Invulneravel":
                {
                    var id = Who();
                    var fighter = _play.Fighters.GetValueOrDefault(id) ?? throw NotFound($"\"{id}\" não é combatente");
                    fighter.Invulnerable = Math.Max(fighter.Invulnerable, Amount("segundos"));
                    break;
                }

            case "Atacar":
                Check(Attack(Who(), WhoOrNone("alvo")));
                break;
            case "Equipar":
                if (Equip(Who(), Text("arma")) is { } unknown)
                {
                    throw NotFound(unknown);
                }

                break;
            case "Empurrar":
                Push(FindBody(Who()).Id, Point("velocidade"));
                break;
            case "Explodir":
                {
                    var center = Vec3Of(fields?["ponto"]) is { } p ? Vec(p) : N.Zero;
                    var at = WhoOrNone("entidade");
                    Explode(at.Length > 0 ? Sphere(Find(at)).Center + center : center, fields?["explosao"] as JsonObject ?? throw Invalid("Explodir: campo \"explosao\" ausente"));
                    break;
                }

            case "Alertar":
                {
                    var prey = Find(Who()).Id;
                    var group = OptionalText(fields, "grupo");
                    foreach (var e in _entities.Values.Where(e => e.Alive && e.Id != prey && e.Tags.Contains("inimigo") && (group.Length == 0 || (e.Props.TryGetValue("grupo", out var g) && g.StringValue == group))))
                    {
                        MotionOf(e.Id).Route = new Route(N.Zero, prey, 1.5f, 2f, 1f);
                        Emit("enemy.alert", e.Id, prey, new Dictionary<string, Value> { ["motivo"] = Of("aviso") });
                    }

                    break;
                }

            case "Repor":
                RestoreNeed(PlayerId, Text("necessidade"), Amount("quantidade"));
                break;
            case "Largar":
                if (StartRace(Text("corrida")) is { } noRace)
                {
                    Check(noRace);
                }

                break;
            case "MostrarTela":
                ShowScreenCore(Text("tela"), Data(fields?["dados"]));
                break;
            case "EsconderTela":
                HideScreenCore(Text("tela"));
                break;
            case "TocarSom":
                PlaySoundCore(Text("som"), WhoOrNone("entidade"), Vec3Of(fields?["ponto"]), Number(fields, "volume", 1f), Number(fields, "tom", 1f));
                break;
            case "PararSom":
                StopSoundCore(Text("som"), WhoOrNone("entidade"));
                break;
            case "Musica":
                SetMusicCore(OptionalText(fields, "estado"));
                break;
            case "Animar":
                Animate(Who(), Text("clipe"), Number(fields, "peso", 1f), Number(fields, "velocidade", 1f), Flag(fields, "repetir", false));
                break;
            case "Expressao":
                Emit("face.expression", FindBody(Who()).Id, string.Empty, new Dictionary<string, Value> { ["expressao"] = Of(Text("expressao")), ["intensidade"] = Of(Number(fields, "intensidade", 1f)) });
                break;
            case "Acao":
                {
                    var request = new ActionRequest { Entity = Who(), Action = Text("acao"), Value = Number(fields, "valor", 1f) };
                    CheckAction(request);
                    PerformAction(Find(request.Entity), request);
                    break;
                }

            case "ConcluirObjetivo" or "FalharObjetivo":
                if (ObjectiveStatusCore(Text("id")).Length == 0)
                {
                    throw NotFound($"objetivo \"{Text("id")}\" não existe");
                }

                SetObjective(Text("id"), variant == "ConcluirObjetivo" ? "done" : "failed");
                break;
            case "Checkpoint":
                SaveCheckpoint(Text("id"));
                break;
            case "Vencer" or "Perder":
                Finish(variant == "Vencer", fields, context);
                break;
            case "EmitirParticulas":
                EmitParticles(Text("material"), Point("ponto"), fields!);
                break;
            case "Aquecer":
                {
                    var region = Find(Text("regiao"));
                    var center = Position(region);
                    var radius = region.Props.TryGetValue("raio", out var r) ? (float)(AsNumber(r) ?? 0) : Sphere(region).Radius;
                    HeatParticles(p => N.Distance(p, center) <= radius, Amount("graus"));
                    break;
                }

            case "Emitir":
                Find(Who()).Props["ligado"] = Of(Flag(fields, "ligado", true));
                break;
            case "Se":
                {
                    var value = _evaluator.Evaluate(Text("condicao"), out var error);
                    if (error is not null)
                    {
                        throw Invalid($"Se: condição inválida: {error}");
                    }

                    foreach (var inner in fields?[value ? "entao" : "senao"] as JsonArray ?? [])
                    {
                        RunEffect(inner, context);
                    }

                    break;
                }

            default:
                Log("info", "efeitos", $"{variant} (só registrado pela FakeEngine)");
                break;
        }
    }

    private void Create(string wanted, JsonObject fields, N point, EffectContext context)
    {
        var (model, modelFields) = Variant(fields["modelo"]);
        var id = UniqueId(wanted);
        Entity entity;
        if (model == "Prefab")
        {
            entity = NewEntity(id, id, "prefab", At(0, 0, 0));
            entity.Props["prefab"] = Of(OptionalText(modelFields, "caminho"));
            foreach (var (key, value) in Data(modelFields?["params"]))
            {
                entity.Props[key] = value;
            }
        }
        else if (model == "Entidade")
        {
            var source = OptionalText(modelFields, "id");
            entity = (_play.Hidden.GetValueOrDefault(source) ?? Find(source)).Clone();
            entity.Id = id;
        }
        else
        {
            throw Invalid($"Criar: modelo desconhecido '{model}'");
        }

        Place(entity, point);
        entity.Tags.Add((fields["tags"] as JsonArray ?? []).Select(t => t!.GetValue<string>()).Where(t => !entity.Tags.Contains(t)).ToList());
        _entities[id] = entity;
        Emit("entity.spawned", id, string.Empty, new Dictionary<string, Value> { ["origem"] = Of(context.Actor) });
    }

    private void Finish(bool won, JsonObject? fields, EffectContext context)
    {
        if (_outcome != "playing")
        {
            return;
        }

        _outcome = won ? "won" : "lost";
        Emit(won ? "game.won" : "game.lost", string.Empty, string.Empty, new Dictionary<string, Value> { ["motivo"] = Of(OptionalText(fields, "motivo")) });
        var exit = fields?["saida"] as JsonObject;
        if (OptionalText(exit, "tela") is { Length: > 0 } screen)
        {
            ShowScreenCore(screen, []);
        }

        if (OptionalText(exit, "musica") is { Length: > 0 } music)
        {
            SetMusicCore(music);
        }

        foreach (var effect in exit?["efeitos"] as JsonArray ?? [])
        {
            RunEffect(effect, context);
        }
    }

    private void EmitParticles(string material, N center, JsonObject fields)
    {
        var index = Array.IndexOf(s_materials, material);
        if (index < 0)
        {
            throw Invalid($"material desconhecido \"{material}\" (há {string.Join(", ", s_materials)})");
        }

        var count = (int)Number(fields, "quantidade", 0f);
        var radius = Number(fields, "raio", 0f);
        if (count < 0 || radius < 0f || _play.Emitted.Count + count > MaxEmittedParticles)
        {
            throw Invalid($"EmitirParticulas: raio e quantidade não podem ser negativos, e a FakeEngine guarda até {MaxEmittedParticles} partículas soltas");
        }

        var velocity = Vec3Of(fields["velocidade"]) is { } v ? Vec(v) : N.Zero;
        var temperature = Number(fields, "temperatura", 20f);
        var size = Number(fields, "tamanho", 0.05f);
        for (var i = 0; i < count; i++)
        {
            // Espiral de Fibonacci na esfera: espalha por igual e sai sempre igual.
            var y = 1f - (2f * (i + 0.5f) / count);
            var ring = MathF.Sqrt(1f - (y * y));
            var angle = i * 2.3999632f;
            var r = radius * MathF.Cbrt((i + 0.5f) / count);
            _play.Emitted.Add(new Particle(center + (new N(ring * MathF.Cos(angle), y, ring * MathF.Sin(angle)) * r), velocity, temperature, size, index));
        }
    }

    private void HeatParticles(Func<N, bool> inside, float degrees)
    {
        foreach (var p in DemoParticleSet(_time))
        {
            if (inside(Vec(p.Position)))
            {
                _play.DemoHeat[p.Id] += degrees;
            }
        }

        for (var i = 0; i < _play.Emitted.Count; i++)
        {
            if (inside(_play.Emitted[i].Position))
            {
                _play.Emitted[i] = _play.Emitted[i] with { Temperature = _play.Emitted[i].Temperature + degrees };
            }
        }
    }

    private static Dictionary<string, Value> Data(JsonNode? node) =>
        (node as JsonObject ?? []).ToDictionary(p => p.Key, p => OfJson(p.Value), StringComparer.Ordinal);

    private static string OptionalText(JsonObject? fields, string key, string fallback = "") =>
        fields?[key] is JsonValue value && value.TryGetValue<string>(out var s) && s.Length > 0 ? s : fallback;

    private static float Number(JsonObject? fields, string key, float fallback) =>
        fields?[key] is JsonValue value ? (float)value.GetValue<double>() : fallback;

    private static bool Flag(JsonObject? fields, string key, bool fallback) =>
        fields?[key] is JsonValue value ? value.GetValue<bool>() : fallback;

    private static string TextOf(IDictionary<string, Value> data, string key, string fallback = "") =>
        data.TryGetValue(key, out var value) && value.StringValue.Length > 0 ? value.StringValue : fallback;

    // ================================================================== leitura para o controle HTTP

    public object GameplaySnapshot()
    {
        lock (_gate)
        {
            return new
            {
                inventarios = _play.Inventories,
                combate = _play.Fighters.ToDictionary(
                    f => f.Key,
                    f => new { vida = _entities.TryGetValue(f.Key, out var e) ? e.Health : 0, arma = f.Value.Weapon, pentes = f.Value.Magazines }),
                necessidades = _play.Needs.ToDictionary(n => n.Key, n => n.Value.ToDictionary(v => v.Id, v => v.Value)),
                corrida = new
                {
                    largou = _play.Race.Started,
                    contagem = _play.Race.Countdown,
                    tempo = _play.Race.Time,
                    corredores = _play.Race.Racers.Select(r => new { entidade = r.Entity, volta = r.Lap, chegada = r.Finish }),
                },
                telas = _play.Screens,
                musica = _play.Music,
                sons = _play.Sounds,
            };
        }
    }

    // ================================================================== estado

    private readonly record struct EffectContext(string Actor, string Target);

    private sealed class PlayerInput
    {
        public FakeInput Host { get; set; } = FakeInput.None;

        public ulong Frame { get; set; }

        public SortedSet<string> Keys { get; set; } = new(StringComparer.Ordinal);

        public SortedDictionary<string, System.Numerics.Vector2> Actions { get; set; } = new(StringComparer.Ordinal);

        public SortedDictionary<string, System.Numerics.Vector2> Before { get; set; } = new(StringComparer.Ordinal);
    }

    /// <summary>Parte da jogabilidade que entra nos snapshots e no desfazer.</summary>
    private sealed class GameplayState
    {
        public SortedDictionary<string, SortedDictionary<string, uint>> Inventories { get; private init; } = new(StringComparer.Ordinal);

        public SortedDictionary<string, Fighter> Fighters { get; private init; } = new(StringComparer.Ordinal);

        public SortedDictionary<string, Motion> Motions { get; private init; } = new(StringComparer.Ordinal);

        public SortedDictionary<string, List<NeedLevel>> Needs { get; private init; } = new(StringComparer.Ordinal);

        public SortedDictionary<string, Entity> Hidden { get; private init; } = new(StringComparer.Ordinal);

        public SortedDictionary<string, int?> Stock { get; private init; } = new(StringComparer.Ordinal);

        public SortedSet<string> Screens { get; private init; } = new(StringComparer.Ordinal);

        public SortedSet<string> Sounds { get; private init; } = new(StringComparer.Ordinal);

        public List<Particle> Emitted { get; private init; } = [];

        public float[] DemoHeat { get; private init; } = new float[DemoParticles];

        public RaceRun Race { get; set; } = new(0, []);

        public string Music { get; set; } = FakeRules.DefaultMusic;

        public GameplayState Clone()
        {
            var copy = new GameplayState
            {
                Stock = new(Stock, StringComparer.Ordinal),
                Screens = new(Screens, StringComparer.Ordinal),
                Sounds = new(Sounds, StringComparer.Ordinal),
                Emitted = [.. Emitted],
                DemoHeat = [.. DemoHeat],
                Race = Race.Clone(),
                Music = Music,
            };
            foreach (var (id, items) in Inventories)
            {
                copy.Inventories[id] = new(items, StringComparer.Ordinal);
            }

            foreach (var (id, fighter) in Fighters)
            {
                copy.Fighters[id] = fighter.Clone();
            }

            foreach (var (id, motion) in Motions)
            {
                copy.Motions[id] = motion.Clone();
            }

            foreach (var (id, needs) in Needs)
            {
                copy.Needs[id] = needs.Select(n => n.Clone()).ToList();
            }

            foreach (var (id, entity) in Hidden)
            {
                copy.Hidden[id] = entity.Clone();
            }

            return copy;
        }
    }

    private sealed class Fighter(string team, float maxHealth, List<string> weapons)
    {
        public string Team { get; } = team;

        public float MaxHealth { get; } = maxHealth;

        public List<string> Weapons { get; } = weapons;

        public string Weapon { get; set; } = weapons.FirstOrDefault() ?? string.Empty;

        /// <summary>Tiros em cada pente; arma ausente = pente ainda cheio.</summary>
        public SortedDictionary<string, int> Magazines { get; private init; } = new(StringComparer.Ordinal);

        public float Cooldown { get; set; }

        public float Reload { get; set; }

        public float Invulnerable { get; set; }

        public int Rounds(FakeWeapon weapon) => Magazines.TryGetValue(weapon.Id, out var n) ? n : weapon.Magazine ?? 0;

        public Fighter Clone() => new(Team, MaxHealth, [.. Weapons])
        {
            Weapon = Weapon,
            Magazines = new(Magazines, StringComparer.Ordinal),
            Cooldown = Cooldown,
            Reload = Reload,
            Invulnerable = Invulnerable,
        };
    }

    private sealed class Motion
    {
        /// <summary>Embalo (impulsos, empurrões, queda), m/s; o andar não entra aqui.</summary>
        public N Velocity { get; set; }

        /// <summary>Velocidade real do último passo, medida pela posição.</summary>
        public N Measured { get; set; }

        public N? Before { get; set; }

        public Route? Route { get; set; }

        public Slide? Slide { get; set; }

        public Motion Clone() => (Motion)MemberwiseClone();
    }

    /// <summary>Caminhada: até um ponto, ou seguindo <paramref name="Target"/> entre as distâncias dadas.</summary>
    private sealed record Route(N Point, string Target, float Arrive, float Max, float Speed, bool Waiting = false);

    private sealed record Slide(N To, float Left);

    private readonly record struct Particle(N Position, N Velocity, float Temperature, float Size, int Material);

    private sealed class NeedLevel(string id, string name, float value, float max, float perMinute)
    {
        public string Id { get; } = id;

        public string Name { get; } = name;

        public float Value { get; set; } = value;

        public float Max { get; } = max;

        public float PerMinute { get; } = perMinute;

        public NeedLevel Clone() => new(Id, Name, Value, Max, PerMinute);
    }

    private sealed class RaceRun(double countdown, List<RacerRun> racers)
    {
        public bool Started { get; set; }

        public double Countdown { get; set; } = countdown;

        public double Time { get; set; }

        public List<RacerRun> Racers { get; } = racers;

        public RaceRun Clone() => new(Countdown, Racers.Select(r => r.Clone()).ToList()) { Started = Started, Time = Time };
    }

    private sealed class RacerRun(string entity)
    {
        public string Entity { get; } = entity;

        public uint Lap { get; set; } = 1;

        /// <summary>Próximo ponto; o 0 é a largada e a chegada.</summary>
        public int Next { get; set; } = 1;

        public double LapStart { get; set; }

        public double? BestLap { get; set; }

        public double? Finish { get; set; }

        public RacerRun Clone() => (RacerRun)MemberwiseClone();
    }
}
