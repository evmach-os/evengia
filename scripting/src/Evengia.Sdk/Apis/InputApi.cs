using Proto = Evengia.Protocol.V1;

namespace Evengia.Sdk;

/// <summary>Ação nomeada do mapeamento de controles (<c>andar</c>, <c>pular</c>, <c>interagir</c>...) num instante.</summary>
/// <param name="Value">Valor: botão 0/1 ou eixo -1..1.</param>
/// <param name="X">Eixo X das ações 2D.</param>
/// <param name="Y">Eixo Y das ações 2D.</param>
/// <param name="Pressed">Foi pressionada neste quadro.</param>
/// <param name="Released">Foi solta neste quadro.</param>
public readonly record struct ActionState(float Value, float X, float Y, bool Pressed, bool Released)
{
    /// <summary>Está acionada (valor ou eixo com pelo menos metade do curso)?</summary>
    public bool Held => MathF.Abs(Value) >= 0.5f || ((X * X) + (Y * Y)) >= 0.25f;
}

/// <summary>Entrada de um jogador no último quadro. Nomes em português, como em <see cref="InputApi.Normalize"/>.</summary>
/// <param name="Player">Jogador (0 = principal).</param>
/// <param name="Frame">Quadro da leitura.</param>
/// <param name="Keys">Teclas mantidas.</param>
/// <param name="MouseButtons">Botões do mouse mantidos (<c>esquerdo</c>, <c>direito</c>, <c>meio</c>).</param>
/// <param name="MouseDx">Movimento horizontal do mouse no quadro.</param>
/// <param name="MouseDy">Movimento vertical do mouse no quadro (positivo = para cima).</param>
/// <param name="Wheel">Roda do mouse no quadro.</param>
/// <param name="PadButtons">Botões do controle mantidos (<c>sul</c>, <c>leste</c>, <c>lb</c>...).</param>
/// <param name="PadAxes">Eixos do controle (<c>lx</c>, <c>ly</c>, <c>rx</c>, <c>ry</c>, <c>lt</c>, <c>rt</c>).</param>
/// <param name="Actions">Ações nomeadas.</param>
public sealed record InputState(
    uint Player,
    ulong Frame,
    IReadOnlySet<string> Keys,
    IReadOnlySet<string> MouseButtons,
    float MouseDx,
    float MouseDy,
    float Wheel,
    IReadOnlySet<string> PadButtons,
    IReadOnlyDictionary<string, float> PadAxes,
    IReadOnlyDictionary<string, ActionState> Actions)
{
    internal static InputState FromProto(Proto.InputState s) => new(
        s.Player,
        s.Frame,
        s.Keys.ToHashSet(StringComparer.Ordinal),
        s.MouseButtons.ToHashSet(StringComparer.Ordinal),
        s.MouseDx,
        s.MouseDy,
        s.Wheel,
        s.PadButtons.ToHashSet(StringComparer.Ordinal),
        new Dictionary<string, float>(s.PadAxes, StringComparer.Ordinal).AsReadOnly(),
        s.Actions.ToDictionary(
            a => a.Key,
            a => new ActionState(a.Value.Value, a.Value.X, a.Value.Y, a.Value.Pressed, a.Value.Released),
            StringComparer.Ordinal).AsReadOnly());
}

/// <summary>Ação nomeada e as entradas ligadas a ela.</summary>
/// <param name="Action">Nome da ação.</param>
/// <param name="Description">Descrição para exibir.</param>
/// <param name="Bindings">Entradas (teclas, botões, eixos).</param>
public sealed record InputBinding(string Action, string Description, IReadOnlyList<string> Bindings);

/// <summary>
/// Entrada do jogador. As consultas (<see cref="KeyPressed"/>, <see cref="ActionHeld"/>...) usam uma leitura por tick
/// para cada jogador, feita na primeira consulta: todas as do mesmo tick veem o mesmo quadro. "Pressionada" e "solta"
/// comparam com a leitura anterior deste script, então consulte a cada tick; um toque que começa e termina entre dois
/// ticks não é visto. Fora do host de scripts não há ticks: chame <see cref="Refresh"/> a cada volta do seu laço.
/// </summary>
public sealed class InputApi
{
    private const string Service = "Input";

    private readonly EngineClient _engine;
    private readonly Func<long> _tick;
    private readonly Lock _gate = new();
    private readonly Dictionary<uint, Reading> _readings = [];

    internal InputApi(EngineClient engine, Func<long> tick)
    {
        _engine = engine;
        _tick = tick;
    }

    /// <summary>A leitura deste tick.</summary>
    public InputState State(uint player = 0) => Current(player).State;

    /// <summary>Lê de novo agora e passa a comparar com a leitura anterior.</summary>
    public InputState Refresh(uint player = 0) =>
        Store(player, _engine.Call(o => _engine.InputRpc.GetState(new Proto.InputRequest { Player = player }, o), Reads(player), Service));

    /// <summary>Versão assíncrona de <see cref="Refresh"/>.</summary>
    public async Task<InputState> RefreshAsync(uint player = 0, CancellationToken ct = default) =>
        Store(player, await _engine.CallAsync(o => _engine.InputRpc.GetStateAsync(new Proto.InputRequest { Player = player }, o), Reads(player), ct, Service).ConfigureAwait(false));

    /// <summary>A tecla acabou de ser pressionada?</summary>
    public bool KeyPressed(string key, uint player = 0) => Current(player).Rose(s => s.Keys, Normalize(key));

    /// <summary>A tecla está mantida?</summary>
    public bool KeyHeld(string key, uint player = 0) => State(player).Keys.Contains(Normalize(key));

    /// <summary>A tecla acabou de ser solta?</summary>
    public bool KeyReleased(string key, uint player = 0) => Current(player).Fell(s => s.Keys, Normalize(key));

    /// <summary>O botão (do mouse ou do controle) acabou de ser pressionado?</summary>
    public bool ButtonPressed(string button, uint player = 0)
    {
        var (reading, name) = (Current(player), Normalize(button));
        return reading.Rose(s => s.MouseButtons, name) || reading.Rose(s => s.PadButtons, name);
    }

    /// <summary>O botão (do mouse ou do controle) está mantido?</summary>
    public bool ButtonHeld(string button, uint player = 0)
    {
        var (state, name) = (State(player), Normalize(button));
        return state.MouseButtons.Contains(name) || state.PadButtons.Contains(name);
    }

    /// <summary>O botão (do mouse ou do controle) acabou de ser solto?</summary>
    public bool ButtonReleased(string button, uint player = 0)
    {
        var (reading, name) = (Current(player), Normalize(button));
        return reading.Fell(s => s.MouseButtons, name) || reading.Fell(s => s.PadButtons, name);
    }

    /// <summary>Eixo do controle (<c>lx</c>, <c>ly</c>, <c>rx</c>, <c>ry</c>, <c>lt</c>, <c>rt</c>); 0 se não há controle.</summary>
    public float Axis(string axis, uint player = 0) => State(player).PadAxes.GetValueOrDefault(Normalize(axis));

    /// <summary>
    /// Ação nomeada; toda zerada se o quadro não a traz (parada ou inexistente: as que existem estão em
    /// <see cref="Bindings"/>).
    /// </summary>
    public ActionState Action(string action, uint player = 0)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(action);
        return State(player).Actions.GetValueOrDefault(action);
    }

    /// <summary>A ação acabou de ser acionada?</summary>
    public bool ActionPressed(string action, uint player = 0)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(action);
        return Current(player).ActionRose(action);
    }

    /// <summary>A ação está mantida?</summary>
    public bool ActionHeld(string action, uint player = 0) => Action(action, player).Held;

    /// <summary>A ação acabou de ser solta?</summary>
    public bool ActionReleased(string action, uint player = 0)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(action);
        return Current(player).ActionFell(action);
    }

    /// <summary>Ações nomeadas do projeto e as entradas ligadas a cada uma.</summary>
    public IReadOnlyList<InputBinding> Bindings() =>
        ToList(_engine.Call(o => _engine.InputRpc.GetBindings(new Proto.Empty(), o), "ler o mapeamento de controles", Service));

    /// <summary>Versão assíncrona de <see cref="Bindings"/>.</summary>
    public async Task<IReadOnlyList<InputBinding>> BindingsAsync(CancellationToken ct = default) =>
        ToList(await _engine.CallAsync(o => _engine.InputRpc.GetBindingsAsync(new Proto.Empty(), o), "ler o mapeamento de controles", ct, Service).ConfigureAwait(false));

    /// <summary>
    /// Nome de tecla, botão ou eixo como o núcleo usa: minúsculas, sem acento, <c>_</c> no lugar de espaço, e os nomes
    /// comuns em inglês traduzidos (<c>space</c> vira <c>espaco</c>, <c>up</c> vira <c>seta_cima</c>).
    /// </summary>
    public static string Normalize(string name)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(name);
        var plain = string.Concat(name.Trim().ToLowerInvariant().Select(c => c switch
        {
            'á' or 'à' or 'â' or 'ã' => 'a',
            'é' or 'ê' => 'e',
            'í' => 'i',
            'ó' or 'ô' or 'õ' => 'o',
            'ú' or 'ü' => 'u',
            'ç' => 'c',
            ' ' or '-' => '_',
            _ => c,
        }));
        return plain switch
        {
            "space" or "spacebar" => "espaco",
            "return" or "enter_key" => "enter",
            "escape" => "esc",
            "backspace" => "retrocesso",
            "lshift" or "left_shift" or "shiftleft" or "shift_left" => "shift_esq",
            "rshift" or "right_shift" or "shiftright" or "shift_right" => "shift_dir",
            "lctrl" or "left_ctrl" or "controlleft" or "ctrl_left" or "left_control" => "ctrl_esq",
            "rctrl" or "right_ctrl" or "controlright" or "ctrl_right" or "right_control" => "ctrl_dir",
            "control" => "ctrl",
            "lalt" or "left_alt" or "altleft" => "alt_esq",
            "ralt" or "right_alt" or "altright" or "altgr" => "alt_dir",
            "up" or "arrowup" or "arrow_up" => "seta_cima",
            "down" or "arrowdown" or "arrow_down" => "seta_baixo",
            "left" or "arrowleft" or "arrow_left" => "seta_esquerda",
            "right" or "arrowright" or "arrow_right" => "seta_direita",
            "mouse_left" or "lmb" => "esquerdo",
            "mouse_right" or "rmb" => "direito",
            "middle" or "mouse_middle" or "mmb" => "meio",
            "south" or "cross" => "sul",
            "east" or "circle" => "leste",
            "west" or "square" => "oeste",
            "north" or "triangle" => "norte",
            "back" or "share" => "select",
            "options" or "menu" => "start",
            "guide" or "home_button" => "guia",
            "leftstick" or "left_stick" => "l3",
            "rightstick" or "right_stick" => "r3",
            "dpad_up" => "dpad_cima",
            "dpad_down" => "dpad_baixo",
            "dpad_left" => "dpad_esquerda",
            "dpad_right" => "dpad_direita",
            "leftx" or "left_x" => "lx",
            "lefty" or "left_y" => "ly",
            "rightx" or "right_x" => "rx",
            "righty" or "right_y" => "ry",
            "lefttrigger" or "left_trigger" or "l2" => "lt",
            "righttrigger" or "right_trigger" or "r2" => "rt",
            "leftbumper" or "left_bumper" or "l1" => "lb",
            "rightbumper" or "right_bumper" or "r1" => "rb",
            _ => plain,
        };
    }

    private static string Reads(uint player) => $"ler a entrada do jogador {player}";

    private Reading Current(uint player)
    {
        lock (_gate)
        {
            if (_readings.TryGetValue(player, out var reading) && reading.Tick == _tick())
            {
                return reading;
            }
        }

        Refresh(player);
        lock (_gate)
        {
            return _readings[player];
        }
    }

    private InputState Store(uint player, Proto.InputState proto)
    {
        var state = InputState.FromProto(proto);
        lock (_gate)
        {
            _readings[player] = new Reading(_tick(), state, _readings.GetValueOrDefault(player)?.State);
        }

        return state;
    }

    private static IReadOnlyList<InputBinding> ToList(Proto.BindingList list) =>
        list.Bindings.Select(b => new InputBinding(b.Action, b.Description, b.Bindings.ToList().AsReadOnly())).ToList().AsReadOnly();

    /// <summary>Uma leitura e a anterior. No mesmo quadro nada mudou: não há pressionada nem solta.</summary>
    private sealed class Reading(long tick, InputState state, InputState? previous)
    {
        public long Tick { get; } = tick;

        public InputState State { get; } = state;

        private bool SameFrame => previous is not null && previous.Frame == State.Frame;

        public bool Rose(Func<InputState, IReadOnlySet<string>> set, string name) =>
            previous is not null && !SameFrame && set(State).Contains(name) && !set(previous).Contains(name);

        public bool Fell(Func<InputState, IReadOnlySet<string>> set, string name) =>
            previous is not null && !SameFrame && !set(State).Contains(name) && set(previous).Contains(name);

        public bool ActionRose(string name)
        {
            var now = State.Actions.GetValueOrDefault(name);
            return !SameFrame && (now.Pressed || (previous is not null && now.Held && !previous.Actions.GetValueOrDefault(name).Held));
        }

        public bool ActionFell(string name)
        {
            var now = State.Actions.GetValueOrDefault(name);
            return !SameFrame && (now.Released || (previous is not null && !now.Held && previous.Actions.GetValueOrDefault(name).Held));
        }
    }
}
