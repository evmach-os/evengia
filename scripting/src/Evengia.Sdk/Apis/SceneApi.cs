using System.Text.Json.Nodes;
using Proto = Evengia.Protocol.V1;

namespace Evengia.Sdk;

/// <summary>
/// Operação do compositor de cena no JSON real de <c>world::edit::SceneOp</c> (docs/CONTRACTS.md §7): enum externo do
/// serde com as variantes do núcleo (<c>AdicionarEntidade</c>, <c>RemoverEntidade</c>, <c>Transformar</c>,
/// <c>DefinirPropriedade</c>, <c>ColocarPrefab</c>, <c>PintarMaterial</c>, <c>DefinirAmbiente</c>, <c>Camera</c>,
/// <c>Fonte</c>, <c>Jogo</c>, <c>Renomear</c>, <c>Lote</c>), campos em snake_case, <c>Vec3</c> = <c>[x, y, z]</c>,
/// <c>Quat</c> = <c>[x, y, z, w]</c>, <c>Transform</c> = <c>{"translation", "rotation", "scale"}</c>. As regras de jogo
/// vão dentro de <c>{"Jogo": GameOp}</c> (operações do crate <c>game</c>: <c>DefinirVariavel</c>, <c>AddTrigger</c>,
/// <c>AddRule</c>, <c>Adicionar</c>, <c>Remover</c>...). Os atalhos cobrem as operações comuns; para o resto use
/// <see cref="Custom(string, IReadOnlyDictionary{string, object?}?)"/>, <see cref="Game"/> ou <see cref="Raw"/>. O
/// núcleo responde <see cref="EngineErrorKind.InvalidArgument"/> se não conhecer a variante ou os campos.
/// </summary>
public sealed class SceneOp
{
    /// <summary>Campos de primeiro nível de uma entidade da cena (o resto vai para <c>kind.props</c>).</summary>
    private static readonly HashSet<string> s_entityFields = new(StringComparer.Ordinal)
    {
        "id", "nome", "transform", "tags", "kind", "quando", "chance",
    };

    private readonly JsonNode _json;
    private readonly JsonNode? _ruleAction;

    private SceneOp(JsonNode json, JsonNode? ruleAction = null)
    {
        _json = json;
        _ruleAction = ruleAction;
        Variant = JsonValues.VariantOf(json);
    }

    /// <summary>Nome da variante de <c>SceneOp</c> (por exemplo <c>ColocarPrefab</c> ou <c>Jogo</c>).</summary>
    public string Variant { get; }

    /// <summary>Coloca um prefab (<c>ColocarPrefab</c>).</summary>
    /// <param name="prefab">Caminho do <c>*.prefab.ron</c> (relativo ao projeto) ou nome na biblioteca.</param>
    /// <param name="id">Id da instância.</param>
    /// <param name="at">Onde.</param>
    /// <param name="parameters">Parâmetros do prefab (nulo = os padrões).</param>
    /// <param name="name">Nome para exibir (nulo = nenhum).</param>
    public static SceneOp PlacePrefab(string prefab, string id, Transform at, IReadOnlyDictionary<string, object?>? parameters = null, string? name = null)
    {
        var fields = Fields(("id", id), ("caminho", prefab), ("transform", at), ("params", parameters ?? new Dictionary<string, object?>()));
        if (!string.IsNullOrWhiteSpace(name))
        {
            fields["nome"] = name;
        }

        return new SceneOp(JsonValues.Tagged("ColocarPrefab", fields));
    }

    /// <summary>Coloca um asset de partículas, importado ou gerado (<c>AdicionarEntidade</c> com <c>kind: Asset</c>).</summary>
    public static SceneOp SpawnAsset(string asset, string id, Transform at)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(asset);
        return AddEntity(id, "Asset", new Dictionary<string, object?>(StringComparer.Ordinal) { ["caminho"] = asset }, at);
    }

    /// <summary>Acrescenta um gerador procedural (<c>kind: Gerador</c>: <c>plano</c>, <c>bloco</c>, <c>terreno</c>, <c>arvore</c>...).</summary>
    /// <param name="id">Id da entidade.</param>
    /// <param name="generator">Tipo do gerador.</param>
    /// <param name="parameters">Parâmetros do gerador (por exemplo <c>material</c>, <c>tamanho</c>).</param>
    /// <param name="at">Onde.</param>
    /// <param name="name">Nome para exibir.</param>
    public static SceneOp AddGenerator(string id, string generator, IReadOnlyDictionary<string, object?> parameters, Transform at, string? name = null)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(generator);
        return AddEntity(id, "Gerador", new Dictionary<string, object?>(StringComparer.Ordinal) { ["tipo"] = generator, ["params"] = parameters }, at, name);
    }

    /// <summary>Acrescenta um marcador de jogo (<c>kind: Marcador</c>: <c>spawn</c>, <c>checkpoint</c>...), com propriedades livres.</summary>
    public static SceneOp AddMarker(string id, string type, Transform at, IReadOnlyDictionary<string, object?>? props = null, string? name = null)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(type);
        return AddEntity(id, "Marcador", new Dictionary<string, object?>(StringComparer.Ordinal) { ["tipo"] = type, ["props"] = props ?? new Dictionary<string, object?>() }, at, name);
    }

    /// <summary>Acrescenta uma entidade (<c>AdicionarEntidade</c>) de qualquer tipo.</summary>
    /// <param name="id">Id (sem <c>/</c>).</param>
    /// <param name="kind">Variante de <c>EntityKind</c>: <c>Asset</c>, <c>Gerador</c>, <c>Sdf</c>, <c>Corpo</c>, <c>Prefab</c>, <c>Marcador</c>...</param>
    /// <param name="kindFields">Campos da variante.</param>
    /// <param name="at">Onde.</param>
    /// <param name="name">Nome para exibir.</param>
    /// <param name="tags">Etiquetas.</param>
    public static SceneOp AddEntity(string id, string kind, IReadOnlyDictionary<string, object?> kindFields, Transform at, string? name = null, IEnumerable<string>? tags = null)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(kind);
        ArgumentNullException.ThrowIfNull(kindFields);
        var entity = Fields(("id", id), ("transform", at));
        if (!string.IsNullOrWhiteSpace(name))
        {
            entity["nome"] = name;
        }

        if (tags is not null)
        {
            entity["tags"] = JsonValues.ToNode(tags.ToArray());
        }

        entity["kind"] = JsonValues.Tagged(kind, JsonValues.ToNode(kindFields));
        return new SceneOp(JsonValues.Tagged("AdicionarEntidade", new JsonObject { ["entidade"] = entity }));
    }

    /// <summary>Muda posição, rotação e escala de uma entidade (<c>Transformar</c>).</summary>
    public static SceneOp SetTransform(string id, Transform transform) =>
        new(JsonValues.Tagged("Transformar", Fields(("id", id), ("transform", transform))));

    /// <summary>Remove uma entidade da cena (<c>RemoverEntidade</c>).</summary>
    public static SceneOp Delete(string id) => new(JsonValues.Tagged("RemoverEntidade", Fields(("id", id))));

    /// <summary>Troca o nome para exibir (<c>Renomear</c>).</summary>
    public static SceneOp Rename(string id, string name)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(name);
        return new(JsonValues.Tagged("Renomear", Fields(("id", id), ("nome", name))));
    }

    /// <summary>Troca o id de uma entidade (<c>Renomear</c> com <c>novo_id</c>; as câmeras acompanham).</summary>
    public static SceneOp ChangeId(string id, string newId)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(newId);
        return new(JsonValues.Tagged("Renomear", Fields(("id", id), ("novo_id", newId))));
    }

    /// <summary>
    /// Define (ou apaga, com <paramref name="value"/> nulo) uma propriedade de entidade (<c>DefinirPropriedade</c>).
    /// <paramref name="key"/> é o caminho na entidade (<c>nome</c>, <c>transform.translation</c>,
    /// <c>kind.params.altura</c>); um nome simples sem ponto (por exemplo <c>"aberta"</c>) vira <c>kind.props.aberta</c>,
    /// as propriedades livres de um marcador, que aparecem em <see cref="Entity.Props"/>.
    /// </summary>
    public static SceneOp SetProp(string id, string key, object? value)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(key);
        var path = key.Contains('.', StringComparison.Ordinal) || s_entityFields.Contains(key) ? key : $"kind.props.{key}";
        var fields = Fields(("id", id), ("caminho", path));
        if (value is not null)
        {
            fields["valor"] = JsonValues.ToNode(value);
        }

        return new SceneOp(JsonValues.Tagged("DefinirPropriedade", fields));
    }

    /// <summary>Define (ou apaga) uma propriedade da cena pelo caminho (<c>nome</c>, <c>sim.dt</c>, <c>ambiente.hora_inicial</c>...).</summary>
    public static SceneOp SetSceneProp(string path, object? value)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(path);
        var fields = new JsonObject { ["caminho"] = path };
        if (value is not null)
        {
            fields["valor"] = JsonValues.ToNode(value);
        }

        return new SceneOp(JsonValues.Tagged("DefinirPropriedade", fields));
    }

    /// <summary>Troca as etiquetas da entidade (para acrescentar ou tirar uma, veja <see cref="SceneApi.AddTag"/>).</summary>
    public static SceneOp SetTags(string id, IEnumerable<string> tags)
    {
        ArgumentNullException.ThrowIfNull(tags);
        return new(JsonValues.Tagged("DefinirPropriedade", Fields(("id", id), ("caminho", "tags"), ("valor", tags.Distinct(StringComparer.Ordinal).ToArray()))));
    }

    /// <summary>
    /// Define (ou apaga, com nulo) o valor inicial de uma variável de jogo na cena (<c>{"Jogo": {"DefinirVariavel"}}</c>).
    /// Para o valor em tempo de jogo, use <see cref="VarsApi.Set"/>. Dentro de <see cref="AddRule"/>, vira a ação de
    /// regra que muda a variável em jogo.
    /// </summary>
    public static SceneOp SetVar(string name, object? value)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(name);
        var op = new JsonObject { ["nome"] = name };
        JsonNode rule;
        if (value is null)
        {
            rule = JsonValues.Tagged("ApagarVar", new JsonObject { ["nome"] = name });
        }
        else
        {
            op["valor"] = JsonValues.ToNode(value);
            rule = JsonValues.Tagged("DefinirVar", new JsonObject { ["nome"] = name, ["valor"] = JsonValues.ToNode(value) });
        }

        return new SceneOp(JsonValues.Tagged("Jogo", JsonValues.Tagged("DefinirVariavel", op)), rule);
    }

    /// <summary>Cria um gatilho em forma de caixa (<c>{"Jogo": {"AddTrigger"}}</c>; dispara <c>trigger.enter</c>/<c>trigger.exit</c>).</summary>
    /// <param name="id">Id do gatilho.</param>
    /// <param name="center">Centro, m.</param>
    /// <param name="halfExtents">Meias dimensões da caixa, m.</param>
    /// <param name="filterTag">Só reage a entidades com essa etiqueta (nulo = todas).</param>
    public static SceneOp AddTrigger(string id, Vec3 center, Vec3 halfExtents, string? filterTag = null)
    {
        var fields = Fields(("id", id), ("center", center), ("half_extents", halfExtents));
        if (filterTag is not null)
        {
            fields["filter_tag"] = filterTag;
        }

        return new SceneOp(JsonValues.Tagged("Jogo", JsonValues.Tagged("AddTrigger", fields)));
    }

    /// <summary>
    /// Declara uma regra simples na cena, sem código (<c>{"Jogo": {"AddRule"}}</c>): quando a condição (linguagem de
    /// condições, docs/CONTRACTS.md §9) ficar verdadeira, aplica as ações. Cada operação de <paramref name="then"/>
    /// vira a ação correspondente (<see cref="SetVar"/> muda a variável em jogo; as outras são operações de cena).
    /// </summary>
    /// <param name="id">Id da regra.</param>
    /// <param name="when">Condição, por exemplo <c>var("chaves") &gt;= 1</c>.</param>
    /// <param name="then">Ações quando a condição vira verdadeira.</param>
    /// <param name="once">Dispara só uma vez.</param>
    public static SceneOp AddRule(string id, string when, IEnumerable<SceneOp> then, bool once = true)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(id);
        ArgumentException.ThrowIfNullOrWhiteSpace(when);
        ArgumentNullException.ThrowIfNull(then);
        var actions = new JsonArray();
        foreach (var op in then)
        {
            ArgumentNullException.ThrowIfNull(op);
            actions.Add((op._ruleAction ?? op._json).DeepClone());
        }

        return new SceneOp(JsonValues.Tagged("Jogo", JsonValues.Tagged("AddRule", new JsonObject
        {
            ["id"] = id,
            ["when"] = when,
            ["then"] = actions,
            ["once"] = once,
        })));
    }

    /// <summary>Operação de regras de jogo qualquer (<c>{"Jogo": {"Variante": {...}}}</c>, as <c>GameOp</c> do crate <c>game</c>).</summary>
    public static SceneOp Game(string variant, IReadOnlyDictionary<string, object?>? fields = null)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(variant);
        return new(JsonValues.Tagged("Jogo", JsonValues.Tagged(variant, fields is null ? null : JsonValues.ToNode(fields))));
    }

    /// <summary>Várias operações como uma só (<c>Lote</c>: desfaz tudo junto; se uma falha, nenhuma fica).</summary>
    public static SceneOp Batch(IEnumerable<SceneOp> ops, string? description = null)
    {
        ArgumentNullException.ThrowIfNull(ops);
        var array = new JsonArray();
        foreach (var op in ops)
        {
            ArgumentNullException.ThrowIfNull(op);
            array.Add(op._json.DeepClone());
        }

        var fields = new JsonObject { ["ops"] = array };
        if (!string.IsNullOrWhiteSpace(description))
        {
            fields["descricao"] = description;
        }

        return new SceneOp(JsonValues.Tagged("Lote", fields));
    }

    /// <summary>Variante qualquer de <c>SceneOp</c> com campos (valores: bool, número, texto, Vec3, Quat, Transform, lista ou dicionário).</summary>
    /// <param name="variant">Nome da variante.</param>
    /// <param name="fields">Campos (nulo = variante sem conteúdo, serializada como <c>"Variante"</c>).</param>
    public static SceneOp Custom(string variant, IReadOnlyDictionary<string, object?>? fields = null)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(variant);
        return new SceneOp(JsonValues.Tagged(variant, fields is null ? null : JsonValues.ToNode(fields)));
    }

    /// <summary>Operação a partir do JSON pronto (<c>{"Variante": {...}}</c>).</summary>
    /// <exception cref="ArgumentException">JSON inválido ou que não é variante.</exception>
    public static SceneOp Raw(string json) =>
        new(JsonValues.Parse(json) ?? throw new ArgumentException("JSON de operação vazio", nameof(json)));

    /// <summary>JSON compacto da operação.</summary>
    public string ToJson() => _json.ToJsonString(JsonValues.Compact);

    /// <summary>O JSON.</summary>
    public override string ToString() => ToJson();

    private static JsonObject Fields(params (string Key, object? Value)[] fields)
    {
        var obj = new JsonObject();
        foreach (var (key, value) in fields)
        {
            if (key is "id" or "caminho" or "nome" or "novo_id")
            {
                ArgumentException.ThrowIfNullOrWhiteSpace(value as string, key);
            }

            obj[key] = JsonValues.ToNode(value);
        }

        return obj;
    }
}

/// <summary>Resultado de aplicar operações.</summary>
/// <param name="Ids">Ids criados/alterados, na ordem das operações.</param>
/// <param name="HistoryLength">Tamanho do histórico depois de aplicar.</param>
public sealed record ApplyResult(IReadOnlyList<string> Ids, ulong HistoryLength);

/// <summary>Entrada do histórico de edição.</summary>
/// <param name="Index">Posição no histórico.</param>
/// <param name="Author">Autor: user, claude, script ou ai-builder.</param>
/// <param name="Description">Descrição.</param>
/// <param name="Timestamp">Quando.</param>
/// <param name="Undone">Desfeita.</param>
public sealed record HistoryEntry(ulong Index, string Author, string Description, DateTimeOffset Timestamp, bool Undone)
{
    internal static IReadOnlyList<HistoryEntry> FromProto(Proto.History h) => h.Entries
        .Select(e => new HistoryEntry(e.Index, e.Author, e.Description, DateTimeOffset.FromUnixTimeMilliseconds(e.TimestampMs), e.Undone))
        .ToList()
        .AsReadOnly();
}

/// <summary>
/// Cena (compositor): aplica operações (autor <c>script</c> no histórico, com desfazer), desfaz/refaz, lê o histórico,
/// carrega, salva e lê o texto RON.
/// </summary>
public sealed class SceneApi
{
    /// <summary>Autor registrado no histórico para as operações feitas por scripts.</summary>
    public const string Author = "script";

    private readonly EngineClient _engine;

    internal SceneApi(EngineClient engine) => _engine = engine;

    /// <summary>Aplica operações; todas viram um único passo de desfazer.</summary>
    public ApplyResult Apply(params SceneOp[] ops) => Apply(ops, singleUndoStep: true);

    /// <summary>Aplica operações.</summary>
    /// <param name="ops">Operações, na ordem.</param>
    /// <param name="singleUndoStep">Agrupa tudo num único passo de desfazer.</param>
    public ApplyResult Apply(IEnumerable<SceneOp> ops, bool singleUndoStep = true) =>
        ToResult(_engine.Call(o => _engine.SceneRpc.ApplyOps(Request(ops, singleUndoStep), o), "aplicar operações de cena"));

    /// <summary>Versão assíncrona de <see cref="Apply(IEnumerable{SceneOp}, bool)"/>.</summary>
    public async Task<ApplyResult> ApplyAsync(IEnumerable<SceneOp> ops, bool singleUndoStep = true, CancellationToken ct = default) =>
        ToResult(await _engine.CallAsync(o => _engine.SceneRpc.ApplyOpsAsync(Request(ops, singleUndoStep), o), "aplicar operações de cena", ct).ConfigureAwait(false));

    /// <summary>Aplica operações já em JSON (<c>{"Variante": {...}}</c>), validando só a sintaxe aqui.</summary>
    /// <exception cref="ArgumentException">JSON mal formado.</exception>
    public ApplyResult ApplyRaw(params string[] json) => Apply(json.Select(SceneOp.Raw).ToArray());

    /// <summary>Versão assíncrona de <see cref="ApplyRaw"/>.</summary>
    public Task<ApplyResult> ApplyRawAsync(IEnumerable<string> json, CancellationToken ct = default) =>
        ApplyAsync(json.Select(SceneOp.Raw).ToArray(), true, ct);

    /// <summary>Acrescenta uma etiqueta à entidade (lê as etiquetas atuais e aplica <see cref="SceneOp.SetTags"/>).</summary>
    public ApplyResult AddTag(string id, string tag)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(tag);
        var tags = CurrentTags(id);
        if (!tags.Contains(tag, StringComparer.Ordinal))
        {
            tags.Add(tag);
        }

        return Apply(SceneOp.SetTags(id, tags));
    }

    /// <summary>Tira uma etiqueta da entidade (lê as etiquetas atuais e aplica <see cref="SceneOp.SetTags"/>).</summary>
    public ApplyResult RemoveTag(string id, string tag)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(tag);
        var tags = CurrentTags(id);
        tags.RemoveAll(t => string.Equals(t, tag, StringComparison.Ordinal));
        return Apply(SceneOp.SetTags(id, tags));
    }

    private List<string> CurrentTags(string id)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(id);
        return [.. _engine.Call(o => _engine.EntitiesRpc.Get(new Proto.EntityRequest { Id = id }, o), $"ler a entidade \"{id}\"").Tags];
    }

    /// <summary>Desfaz o último passo.</summary>
    public IReadOnlyList<HistoryEntry> Undo() =>
        HistoryEntry.FromProto(_engine.Call(o => _engine.SceneRpc.Undo(new Proto.Empty(), o), "desfazer"));

    /// <summary>Versão assíncrona de <see cref="Undo"/>.</summary>
    public async Task<IReadOnlyList<HistoryEntry>> UndoAsync(CancellationToken ct = default) =>
        HistoryEntry.FromProto(await _engine.CallAsync(o => _engine.SceneRpc.UndoAsync(new Proto.Empty(), o), "desfazer", ct).ConfigureAwait(false));

    /// <summary>Refaz o último passo desfeito.</summary>
    public IReadOnlyList<HistoryEntry> Redo() =>
        HistoryEntry.FromProto(_engine.Call(o => _engine.SceneRpc.Redo(new Proto.Empty(), o), "refazer"));

    /// <summary>Versão assíncrona de <see cref="Redo"/>.</summary>
    public async Task<IReadOnlyList<HistoryEntry>> RedoAsync(CancellationToken ct = default) =>
        HistoryEntry.FromProto(await _engine.CallAsync(o => _engine.SceneRpc.RedoAsync(new Proto.Empty(), o), "refazer", ct).ConfigureAwait(false));

    /// <summary>Histórico de edição.</summary>
    public IReadOnlyList<HistoryEntry> History() =>
        HistoryEntry.FromProto(_engine.Call(o => _engine.SceneRpc.GetHistory(new Proto.Empty(), o), "ler o histórico"));

    /// <summary>Versão assíncrona de <see cref="History"/>.</summary>
    public async Task<IReadOnlyList<HistoryEntry>> HistoryAsync(CancellationToken ct = default) =>
        HistoryEntry.FromProto(await _engine.CallAsync(o => _engine.SceneRpc.GetHistoryAsync(new Proto.Empty(), o), "ler o histórico", ct).ConfigureAwait(false));

    /// <summary>Carrega uma cena (caminho relativo à pasta do projeto). Prefira a versão assíncrona.</summary>
    public EngineInfo Load(string path) =>
        EngineInfo.FromProto(_engine.Call(o => _engine.SceneRpc.Load(new Proto.SceneFileRequest { Path = path }, o), $"carregar a cena \"{path}\""));

    /// <summary>Versão assíncrona de <see cref="Load"/>.</summary>
    public async Task<EngineInfo> LoadAsync(string path, CancellationToken ct = default) =>
        EngineInfo.FromProto(await _engine.CallAsync(o => _engine.SceneRpc.LoadAsync(new Proto.SceneFileRequest { Path = path }, o), $"carregar a cena \"{path}\"", ct).ConfigureAwait(false));

    /// <summary>Salva a cena (caminho relativo à pasta do projeto; vazio = o arquivo atual).</summary>
    public void Save(string path = "") =>
        _engine.Call(o => _engine.SceneRpc.Save(new Proto.SceneFileRequest { Path = path ?? string.Empty }, o), "salvar a cena");

    /// <summary>Versão assíncrona de <see cref="Save"/>.</summary>
    public Task SaveAsync(string path = "", CancellationToken ct = default) =>
        _engine.CallAsync(o => _engine.SceneRpc.SaveAsync(new Proto.SceneFileRequest { Path = path ?? string.Empty }, o), "salvar a cena", ct);

    /// <summary>Texto RON da cena atual e o caminho dela.</summary>
    public (string Path, string Ron) Text()
    {
        var text = _engine.Call(o => _engine.SceneRpc.GetText(new Proto.Empty(), o), "ler o texto da cena");
        return (text.Path, text.Ron);
    }

    /// <summary>Versão assíncrona de <see cref="Text"/>.</summary>
    public async Task<(string Path, string Ron)> TextAsync(CancellationToken ct = default)
    {
        var text = await _engine.CallAsync(o => _engine.SceneRpc.GetTextAsync(new Proto.Empty(), o), "ler o texto da cena", ct).ConfigureAwait(false);
        return (text.Path, text.Ron);
    }

    private static Proto.ApplyOpsRequest Request(IEnumerable<SceneOp> ops, bool singleUndoStep)
    {
        ArgumentNullException.ThrowIfNull(ops);
        var request = new Proto.ApplyOpsRequest { Author = Author, SingleUndoStep = singleUndoStep };
        foreach (var op in ops)
        {
            ArgumentNullException.ThrowIfNull(op);
            request.Ops.Add(new Proto.SceneOp { Json = op.ToJson() });
        }

        if (request.Ops.Count == 0)
        {
            throw new ArgumentException("nenhuma operação para aplicar", nameof(ops));
        }

        return request;
    }

    private static ApplyResult ToResult(Proto.ApplyOpsReply r) => new(r.Ids.ToList().AsReadOnly(), r.HistoryLen);
}
