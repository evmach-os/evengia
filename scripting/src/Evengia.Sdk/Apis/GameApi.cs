using System.Diagnostics.CodeAnalysis;
using Proto = Evengia.Protocol.V1;

namespace Evengia.Sdk;

/// <summary>Objetivo de jogo.</summary>
/// <param name="Id">Id.</param>
/// <param name="Title">Título.</param>
/// <param name="Status">locked, active, done ou failed.</param>
/// <param name="Optional">Opcional.</param>
/// <param name="DependsOn">Objetivos que precisam estar concluídos antes.</param>
public sealed record Objective(string Id, string Title, string Status, bool Optional, IReadOnlyList<string> DependsOn)
{
    /// <summary>Concluído?</summary>
    public bool IsDone => Status == "done";

    /// <summary>Ativo?</summary>
    public bool IsActive => Status == "active";
}

/// <summary>Objetivos e resultado da partida.</summary>
/// <param name="Objectives">Objetivos.</param>
/// <param name="Outcome">playing, won ou lost.</param>
public sealed record ObjectiveList(IReadOnlyList<Objective> Objectives, string Outcome)
{
    /// <summary>O objetivo de id dado, ou nulo.</summary>
    public Objective? this[string id] => Objectives.FirstOrDefault(o => o.Id == id);

    internal static ObjectiveList FromProto(Proto.ObjectiveList l) => new(
        l.Objectives.Select(o => new Objective(o.Id, o.Title, o.Status, o.Optional, o.DependsOn.ToList().AsReadOnly())).ToList().AsReadOnly(),
        l.Outcome);
}

/// <summary>
/// Variáveis de jogo (as mesmas que a cena, a UI e as condições enxergam: <c>var("chaves")</c>). Valores: bool,
/// número, texto, <see cref="Vec3"/> ou lista; a leitura converte para o tipo pedido (<see cref="ValueConvert"/>).
/// </summary>
public sealed class VarsApi
{
    private readonly EngineClient _engine;

    internal VarsApi(EngineClient engine) => _engine = engine;

    /// <summary>Lê a variável convertida para <typeparamref name="T"/>.</summary>
    /// <exception cref="EngineException">Não existe (<see cref="EngineErrorKind.NotFound"/>).</exception>
    /// <exception cref="InvalidCastException">Existe mas não converte.</exception>
    public T Get<T>(string name)
    {
        if (!TryGetRaw(name, out var value))
        {
            throw new EngineException(EngineErrorKind.NotFound, $"ler a variável \"{name}\": não encontrada");
        }

        return ValueConvert.To<T>(value);
    }

    /// <summary>Lê a variável, ou <paramref name="defaultValue"/> se ela não existe (por exemplo <c>Get("chaves", 0)</c>).</summary>
    /// <exception cref="InvalidCastException">Existe mas não converte.</exception>
    public T Get<T>(string name, T defaultValue) =>
        TryGetRaw(name, out var value) ? ValueConvert.To<T>(value) : defaultValue;

    /// <summary>Tenta ler a variável (falso se não existe ou não converte).</summary>
    public bool TryGet<T>(string name, [MaybeNullWhen(false)] out T value)
    {
        if (TryGetRaw(name, out var raw))
        {
            try
            {
                value = ValueConvert.To<T>(raw)!;
                return true;
            }
            catch (InvalidCastException)
            {
            }
        }

        value = default;
        return false;
    }

    /// <summary>Versão assíncrona de <see cref="Get{T}(string)"/>.</summary>
    public async Task<T> GetAsync<T>(string name, CancellationToken ct = default)
    {
        var (found, value) = await TryGetRawAsync(name, ct).ConfigureAwait(false);
        return found
            ? ValueConvert.To<T>(value)
            : throw new EngineException(EngineErrorKind.NotFound, $"ler a variável \"{name}\": não encontrada");
    }

    /// <summary>Versão assíncrona de <see cref="Get{T}(string, T)"/>.</summary>
    public async Task<T> GetAsync<T>(string name, T defaultValue, CancellationToken ct = default)
    {
        var (found, value) = await TryGetRawAsync(name, ct).ConfigureAwait(false);
        return found ? ValueConvert.To<T>(value) : defaultValue;
    }

    /// <summary>Grava a variável (bool, número, texto, enum, <see cref="Vec3"/>, <see cref="Quat"/> ou lista).</summary>
    /// <exception cref="ArgumentException">Tipo sem representação no contrato.</exception>
    public void Set(string name, object? value) =>
        _engine.Call(o => _engine.GameRpc.SetVar(SetRequest(name, value), o), $"gravar a variável \"{name}\"");

    /// <summary>Versão assíncrona de <see cref="Set"/>.</summary>
    public Task SetAsync(string name, object? value, CancellationToken ct = default) =>
        _engine.CallAsync(o => _engine.GameRpc.SetVarAsync(SetRequest(name, value), o), $"gravar a variável \"{name}\"", ct);

    /// <summary>Soma <paramref name="delta"/> a uma variável inteira (ausente conta como 0) e devolve o novo valor.</summary>
    /// <remarks>Leitura e escrita são duas chamadas: outro cliente pode escrever no meio.</remarks>
    public long Add(string name, long delta = 1)
    {
        var value = Get(name, 0L) + delta;
        Set(name, value);
        return value;
    }

    /// <summary>Versão assíncrona de <see cref="Add"/>.</summary>
    public async Task<long> AddAsync(string name, long delta = 1, CancellationToken ct = default)
    {
        var value = await GetAsync(name, 0L, ct).ConfigureAwait(false) + delta;
        await SetAsync(name, value, ct).ConfigureAwait(false);
        return value;
    }

    /// <summary>Todas as variáveis (valores normalizados).</summary>
    public IReadOnlyDictionary<string, object?> All() =>
        ProtoMap.FromProto(_engine.Call(o => _engine.GameRpc.GetVars(new Proto.Empty(), o), "ler as variáveis").Vars).AsReadOnly();

    /// <summary>Versão assíncrona de <see cref="All"/>.</summary>
    public async Task<IReadOnlyDictionary<string, object?>> AllAsync(CancellationToken ct = default) =>
        ProtoMap.FromProto((await _engine.CallAsync(o => _engine.GameRpc.GetVarsAsync(new Proto.Empty(), o), "ler as variáveis", ct).ConfigureAwait(false)).Vars).AsReadOnly();

    private bool TryGetRaw(string name, out object? value)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(name);
        try
        {
            var proto = _engine.Call(o => _engine.GameRpc.GetVar(new Proto.VarRequest { Name = name }, o), $"ler a variável \"{name}\"");
            value = ProtoMap.FromProto(proto);
            return proto.KindCase != Proto.Value.KindOneofCase.None;
        }
        catch (EngineException ex) when (ex.IsNotFound)
        {
            value = null;
            return false;
        }
    }

    private async Task<(bool Found, object? Value)> TryGetRawAsync(string name, CancellationToken ct)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(name);
        try
        {
            var proto = await _engine.CallAsync(o => _engine.GameRpc.GetVarAsync(new Proto.VarRequest { Name = name }, o), $"ler a variável \"{name}\"", ct).ConfigureAwait(false);
            return (proto.KindCase != Proto.Value.KindOneofCase.None, ProtoMap.FromProto(proto));
        }
        catch (EngineException ex) when (ex.IsNotFound)
        {
            return (false, null);
        }
    }

    private static Proto.SetVarRequest SetRequest(string name, object? value)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(name);
        return new Proto.SetVarRequest { Name = name, Value = ProtoMap.ToProto(value) };
    }
}

/// <summary>
/// Regras de jogo: variáveis, objetivos, condições (a mesma linguagem da cena), eventos e falas. Regras simples ficam
/// declaradas na cena (<see cref="SceneOp.AddRule"/>); o script entra quando a regra não dá conta.
/// </summary>
public sealed class GameApi
{
    /// <summary>Tipo do evento de fala.</summary>
    public const string DialogLineEvent = "dialog.line";

    private readonly EngineClient _engine;

    internal GameApi(EngineClient engine)
    {
        _engine = engine;
        Vars = new VarsApi(engine);
    }

    /// <summary>Variáveis de jogo.</summary>
    public VarsApi Vars { get; }

    /// <summary>Objetivos e resultado da partida.</summary>
    public ObjectiveList Objectives() =>
        ObjectiveList.FromProto(_engine.Call(o => _engine.GameRpc.GetObjectives(new Proto.Empty(), o), "ler os objetivos"));

    /// <summary>Versão assíncrona de <see cref="Objectives"/>.</summary>
    public async Task<ObjectiveList> ObjectivesAsync(CancellationToken ct = default) =>
        ObjectiveList.FromProto(await _engine.CallAsync(o => _engine.GameRpc.GetObjectivesAsync(new Proto.Empty(), o), "ler os objetivos", ct).ConfigureAwait(false));

    /// <summary>
    /// Avalia uma expressão da linguagem de condições (docs/CONTRACTS.md §9), por exemplo
    /// <c>var("chaves") &gt;= 1 and alive("npc1")</c>.
    /// </summary>
    /// <exception cref="EngineException">Expressão inválida (<see cref="EngineErrorKind.InvalidArgument"/>) ou outra falha.</exception>
    public bool Evaluate(string expression) =>
        Unwrap(expression, _engine.Call(o => _engine.GameRpc.Evaluate(new Proto.ConditionRequest { Expression = expression }, o), "avaliar condição"));

    /// <summary>Versão assíncrona de <see cref="Evaluate"/>.</summary>
    public async Task<bool> EvaluateAsync(string expression, CancellationToken ct = default) =>
        Unwrap(expression, await _engine.CallAsync(o => _engine.GameRpc.EvaluateAsync(new Proto.ConditionRequest { Expression = expression }, o), "avaliar condição", ct).ConfigureAwait(false));

    /// <summary>Avalia sem lançar por erro na expressão: devolve falso e a mensagem em <paramref name="error"/>.</summary>
    public bool TryEvaluate(string expression, out bool value, out string? error)
    {
        var reply = _engine.Call(o => _engine.GameRpc.Evaluate(new Proto.ConditionRequest { Expression = expression }, o), "avaliar condição");
        value = reply.Value;
        error = string.IsNullOrEmpty(reply.Error) ? null : reply.Error;
        return error is null;
    }

    /// <summary>Dispara um evento de jogo (chega a todos os scripts e às regras da cena).</summary>
    /// <param name="type">Tipo, por exemplo <c>"porta.aberta"</c>.</param>
    /// <param name="source">Quem causou.</param>
    /// <param name="target">Quem foi afetado.</param>
    /// <param name="data">Dados extras.</param>
    public void Fire(string type, string source = "", string target = "", IReadOnlyDictionary<string, object?>? data = null) =>
        Fire(new GameEvent(type, source, target, data));

    /// <summary>Dispara um evento pronto.</summary>
    public void Fire(GameEvent e)
    {
        ArgumentNullException.ThrowIfNull(e);
        _engine.Call(o => _engine.GameRpc.FireEvent(e.ToFireRequest(), o), $"disparar o evento \"{e.Type}\"");
    }

    /// <summary>Versão assíncrona de <see cref="Fire(string, string, string, IReadOnlyDictionary{string, object?}?)"/>.</summary>
    public Task FireAsync(string type, string source = "", string target = "", IReadOnlyDictionary<string, object?>? data = null, CancellationToken ct = default) =>
        FireAsync(new GameEvent(type, source, target, data), ct);

    /// <summary>Versão assíncrona de <see cref="Fire(GameEvent)"/>.</summary>
    public Task FireAsync(GameEvent e, CancellationToken ct = default)
    {
        ArgumentNullException.ThrowIfNull(e);
        return _engine.CallAsync(o => _engine.GameRpc.FireEventAsync(e.ToFireRequest(), o), $"disparar o evento \"{e.Type}\"", ct);
    }

    /// <summary>
    /// Uma fala de diálogo: dispara <c>dialog.line</c> com origem = quem fala, alvo = para quem (opcional) e os dados
    /// <c>text</c> e <c>duration_s</c>. A UI de jogo mostra o balão; a voz, se houver, sai pelo áudio.
    /// </summary>
    /// <param name="speaker">Entidade que fala.</param>
    /// <param name="text">Texto.</param>
    /// <param name="listener">Para quem (vazio = todos).</param>
    /// <param name="durationS">Tempo na tela, s (0 = automático pelo tamanho do texto).</param>
    public void Say(string speaker, string text, string listener = "", float durationS = 0f) =>
        Fire(DialogLine(speaker, text, listener, durationS));

    /// <summary>Versão assíncrona de <see cref="Say"/>.</summary>
    public Task SayAsync(string speaker, string text, string listener = "", float durationS = 0f, CancellationToken ct = default) =>
        FireAsync(DialogLine(speaker, text, listener, durationS), ct);

    /// <summary>
    /// Manda um comando de jogo (<c>jogo.*</c>, a lista de <c>game::comandos</c>). Os comuns têm método próprio aqui e em
    /// <see cref="WeaponsApi"/>, <see cref="ItemsApi"/> e <see cref="RaceApi"/>.
    /// </summary>
    /// <param name="command">Comando, por exemplo <c>jogo.fabricar</c>.</param>
    /// <param name="source">Quem faz.</param>
    /// <param name="target">Em quem.</param>
    /// <param name="data">Dados do comando.</param>
    public CommandResult Command(string command, string source = "", string target = "", IReadOnlyDictionary<string, object?>? data = null) =>
        _engine.Command(GameplayCalls.Request(command, source, target, data));

    /// <summary>Versão assíncrona de <see cref="Command"/>.</summary>
    public Task<CommandResult> CommandAsync(string command, string source = "", string target = "", IReadOnlyDictionary<string, object?>? data = null, CancellationToken ct = default) =>
        _engine.CommandAsync(GameplayCalls.Request(command, source, target, data), ct);

    /// <summary>Executa uma interação declarada na cena.</summary>
    /// <param name="actor">Quem interage.</param>
    /// <param name="interaction">Id da interação.</param>
    /// <param name="target">Alvo, quando a interação é por etiqueta (vazio = o da interação).</param>
    public CommandResult Interact(string actor, string interaction, string target = "") =>
        _engine.Command(GameplayCalls.Request("jogo.interagir", actor, interaction, Interaction(interaction, target)));

    /// <summary>Versão assíncrona de <see cref="Interact"/>.</summary>
    public Task<CommandResult> InteractAsync(string actor, string interaction, string target = "", CancellationToken ct = default) =>
        _engine.CommandAsync(GameplayCalls.Request("jogo.interagir", actor, interaction, Interaction(interaction, target)), ct);

    /// <summary>Inicia um diálogo com o ator dado.</summary>
    public CommandResult StartDialog(string id, string actor) => _engine.Command("jogo.dialogo", actor, id);

    /// <summary>Versão assíncrona de <see cref="StartDialog"/>.</summary>
    public Task<CommandResult> StartDialogAsync(string id, string actor, CancellationToken ct = default) => _engine.CommandAsync(ct, "jogo.dialogo", actor, id);

    /// <summary>Escolhe uma opção do diálogo ativo (a partir de 0).</summary>
    public CommandResult ChooseOption(int option) => _engine.Command("jogo.escolher", string.Empty, string.Empty, ("opcao", option));

    /// <summary>Versão assíncrona de <see cref="ChooseOption"/>.</summary>
    public Task<CommandResult> ChooseOptionAsync(int option, CancellationToken ct = default) => _engine.CommandAsync(ct, "jogo.escolher", string.Empty, string.Empty, ("opcao", option));

    /// <summary>Pula a fala atual do diálogo.</summary>
    public CommandResult AdvanceDialog() => _engine.Command("jogo.avancar_dialogo", string.Empty, string.Empty);

    /// <summary>Versão assíncrona de <see cref="AdvanceDialog"/>.</summary>
    public Task<CommandResult> AdvanceDialogAsync(CancellationToken ct = default) => _engine.CommandAsync(ct, "jogo.avancar_dialogo", string.Empty, string.Empty);

    /// <summary>Toca um roteiro.</summary>
    public CommandResult StartCutscene(string id) => _engine.Command("jogo.roteiro", string.Empty, id);

    /// <summary>Versão assíncrona de <see cref="StartCutscene"/>.</summary>
    public Task<CommandResult> StartCutsceneAsync(string id, CancellationToken ct = default) => _engine.CommandAsync(ct, "jogo.roteiro", string.Empty, id);

    /// <summary>Para um roteiro.</summary>
    public CommandResult StopCutscene(string id) => _engine.Command("jogo.parar_roteiro", string.Empty, id);

    /// <summary>Versão assíncrona de <see cref="StopCutscene"/>.</summary>
    public Task<CommandResult> StopCutsceneAsync(string id, CancellationToken ct = default) => _engine.CommandAsync(ct, "jogo.parar_roteiro", string.Empty, id);

    /// <summary>Conclui um objetivo.</summary>
    public CommandResult CompleteObjective(string id) => _engine.Command("jogo.objetivo", string.Empty, id, ("status", "done"));

    /// <summary>Versão assíncrona de <see cref="CompleteObjective"/>.</summary>
    public Task<CommandResult> CompleteObjectiveAsync(string id, CancellationToken ct = default) => _engine.CommandAsync(ct, "jogo.objetivo", string.Empty, id, ("status", "done"));

    /// <summary>Falha um objetivo.</summary>
    public CommandResult FailObjective(string id) => _engine.Command("jogo.objetivo", string.Empty, id, ("status", "failed"));

    /// <summary>Versão assíncrona de <see cref="FailObjective"/>.</summary>
    public Task<CommandResult> FailObjectiveAsync(string id, CancellationToken ct = default) => _engine.CommandAsync(ct, "jogo.objetivo", string.Empty, id, ("status", "failed"));

    /// <summary>Grava um checkpoint.</summary>
    public CommandResult Checkpoint(string id) => _engine.Command("jogo.checkpoint", string.Empty, id);

    /// <summary>Versão assíncrona de <see cref="Checkpoint"/>.</summary>
    public Task<CommandResult> CheckpointAsync(string id, CancellationToken ct = default) => _engine.CommandAsync(ct, "jogo.checkpoint", string.Empty, id);

    /// <summary>Volta ao último checkpoint (ou ao ponto de nascimento); o valor da resposta é o checkpoint usado.</summary>
    public CommandResult Respawn() => _engine.Command("jogo.respawn", string.Empty, string.Empty);

    /// <summary>Versão assíncrona de <see cref="Respawn"/>.</summary>
    public Task<CommandResult> RespawnAsync(CancellationToken ct = default) => _engine.CommandAsync(ct, "jogo.respawn", string.Empty, string.Empty);

    private static Dictionary<string, object?> Interaction(string interaction, string target)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(interaction);
        var data = new Dictionary<string, object?>(StringComparer.Ordinal) { ["interacao"] = interaction };
        if (!string.IsNullOrEmpty(target))
        {
            data["alvo"] = target;
        }

        return data;
    }

    private static GameEvent DialogLine(string speaker, string text, string listener, float durationS)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(speaker);
        ArgumentNullException.ThrowIfNull(text);
        return new GameEvent(
            DialogLineEvent,
            speaker,
            listener,
            new Dictionary<string, object?>(StringComparer.Ordinal) { ["text"] = text, ["duration_s"] = durationS });
    }

    private static bool Unwrap(string expression, Proto.ConditionReply reply) =>
        string.IsNullOrEmpty(reply.Error)
            ? reply.Value
            : throw new EngineException(EngineErrorKind.InvalidArgument, $"condição \"{expression}\": {reply.Error}");
}
