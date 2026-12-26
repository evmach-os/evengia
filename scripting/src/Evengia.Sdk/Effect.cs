using System.Text.Json.Nodes;

namespace Evengia.Sdk;

/// <summary>Explosão: o dano e o empurrão caem com a distância.</summary>
/// <param name="Radius">Raio, m.</param>
/// <param name="Damage">Dano no centro.</param>
/// <param name="DamageType">Tipo de dano, cruzado com as resistências de cada um.</param>
/// <param name="Push">Velocidade dada a quem está no centro, m/s.</param>
/// <param name="Heat">Calor somado às partículas no raio, °C.</param>
/// <param name="Sound">Som (nulo = nenhum).</param>
public sealed record Explosion(float Radius = 3f, float Damage = 50f, string DamageType = "explosao", float Push = 8f, float Heat = 0f, string? Sound = null)
{
    internal JsonObject ToNode() => Effect.Fields(
        ("raio", Radius),
        ("dano", Damage),
        ("tipo_dano", DamageType),
        ("empurrao", Push),
        ("calor", Heat),
        ("som", Sound));
}

/// <summary>O que acontece quando a fase termina, em vitória ou derrota. Tudo é opcional.</summary>
public sealed record LevelExit
{
    /// <summary>Câmera a ativar.</summary>
    public string? Camera { get; init; }

    /// <summary>Duração da transição da câmera, s (0 = corte seco).</summary>
    public float CameraTransitionS { get; init; }

    /// <summary>Diálogo a iniciar.</summary>
    public string? Dialog { get; init; }

    /// <summary>Roteiro a tocar.</summary>
    public string? Cutscene { get; init; }

    /// <summary>Tela de resultado.</summary>
    public string? Screen { get; init; }

    /// <summary>Próxima cena (<c>cenas/*.scene.ron</c>).</summary>
    public string? NextScene { get; init; }

    /// <summary>Estado de música.</summary>
    public string? Music { get; init; }

    /// <summary>Outros efeitos.</summary>
    public IReadOnlyList<Effect> Effects { get; init; } = [];

    internal JsonObject ToNode() => Effect.Fields(
        ("camera", Camera),
        ("transicao", Effect.Transition(CameraTransitionS)),
        ("dialogo", Dialog),
        ("roteiro", Cutscene),
        ("tela", Screen),
        ("proxima", NextScene),
        ("musica", Music),
        ("efeitos", Effect.ToArray(Effects)));
}

/// <summary>
/// Efeito do jogo, no JSON da enum <c>game::Effect</c>: o mesmo que gatilhos, objetivos, armas e regras da cena usam.
/// Rode com <see cref="EffectsApi.Run(Effect[])"/>. Onde se pede uma entidade valem também <see cref="Actor"/>,
/// <see cref="Target"/> e <see cref="Player"/>.
/// </summary>
public sealed class Effect
{
    /// <summary>Referência a quem causou: o <c>actor</c> de <see cref="EffectsApi.Run(IEnumerable{Effect}, string, string)"/>.</summary>
    public const string Actor = "@ator";

    /// <summary>Referência ao alvo: o <c>target</c> de <see cref="EffectsApi.Run(IEnumerable{Effect}, string, string)"/>.</summary>
    public const string Target = "@alvo";

    /// <summary>Referência à entidade do jogador.</summary>
    public const string Player = "@jogador";

    private readonly JsonNode _json;

    private Effect(JsonNode json)
    {
        _json = json;
        Variant = JsonValues.VariantOf(json);
    }

    /// <summary>Nome da variante (<c>DarItem</c>, <c>Explodir</c>...).</summary>
    public string Variant { get; }

    // ---- variáveis, itens e eventos

    /// <summary>Define uma variável de jogo (nulo apaga).</summary>
    public static Effect SetVar(string name, object? value) => value is null
        ? Make("ApagarVar", ("nome", Id(name)))
        : Make("DefinirVar", ("nome", Id(name)), ("valor", Dynamic(value)));

    /// <summary>Soma a uma variável numérica (ausente = 0).</summary>
    public static Effect AddVar(string name, double delta) => Make("SomarVar", ("nome", Id(name)), ("delta", delta));

    /// <summary>Dá itens a uma entidade.</summary>
    public static Effect GiveItem(string item, uint count = 1, string entity = Actor) =>
        Make("DarItem", ("entidade", Id(entity)), ("item", Id(item)), ("quantidade", count));

    /// <summary>Tira itens de uma entidade, até o que houver.</summary>
    public static Effect TakeItem(string item, uint count = 1, string entity = Actor) =>
        Make("TirarItem", ("entidade", Id(entity)), ("item", Id(item)), ("quantidade", count));

    /// <summary>Emite um evento de jogo.</summary>
    public static Effect Event(string type, string source = "", string target = "", IReadOnlyDictionary<string, object?>? data = null) =>
        Make("Evento", ("tipo", Id(type)), ("origem", source), ("alvo", target), ("dados", DynamicMap(data)));

    // ---- diálogo, roteiro, câmera e cena

    /// <summary>Inicia um diálogo.</summary>
    public static Effect StartDialog(string id) => Make("IniciarDialogo", ("id", Id(id)));

    /// <summary>Encerra o diálogo ativo.</summary>
    public static Effect EndDialog() => new(JsonValues.Tagged("EncerrarDialogo", null));

    /// <summary>Toca um roteiro.</summary>
    public static Effect StartCutscene(string id) => Make("IniciarRoteiro", ("id", Id(id)));

    /// <summary>Para um roteiro.</summary>
    public static Effect StopCutscene(string id) => Make("PararRoteiro", ("id", Id(id)));

    /// <summary>Troca a câmera ativa.</summary>
    /// <param name="id">Câmera.</param>
    /// <param name="transitionS">Duração da transição, s (0 = corte seco).</param>
    public static Effect Camera(string id, float transitionS = 0f) => Make("Camera", ("id", Id(id)), ("transicao", Transition(transitionS)));

    /// <summary>Aplica uma operação de cena.</summary>
    public static Effect Scene(SceneOp op)
    {
        ArgumentNullException.ThrowIfNull(op);
        return Make("Cena", ("op", JsonValues.Parse(op.ToJson())));
    }

    /// <summary>Uma fala avulsa.</summary>
    /// <param name="speaker">Quem fala.</param>
    /// <param name="text">Texto.</param>
    /// <param name="listener">Para quem (vazio = todos).</param>
    /// <param name="durationS">Tempo na tela, s (0 = pelo tamanho do texto).</param>
    /// <param name="audio">Áudio da fala (nulo = nenhum).</param>
    public static Effect Say(string speaker, string text, string listener = "", float durationS = 0f, string? audio = null) =>
        Make("Falar", ("falante", Id(speaker)), ("texto", text), ("ouvinte", listener), ("duracao_s", durationS), ("audio", audio));

    // ---- entidades

    /// <summary>Dispara agora um spawn declarado na cena.</summary>
    public static Effect Spawn(string spawn) => Make("Spawnar", ("spawn", Id(spawn)));

    /// <summary>Cria uma entidade a partir de um prefab.</summary>
    /// <param name="id">Id da entidade nova (se já existir, ganha sufixo).</param>
    /// <param name="prefab">Caminho do <c>*.prefab.ron</c> ou nome na biblioteca.</param>
    /// <param name="point">Onde, m.</param>
    /// <param name="parameters">Parâmetros do prefab.</param>
    /// <param name="tags">Etiquetas extras.</param>
    public static Effect CreatePrefab(string id, string prefab, Vec3 point, IReadOnlyDictionary<string, object?>? parameters = null, IEnumerable<string>? tags = null) =>
        Make(
            "Criar",
            ("id", Id(id)),
            ("modelo", JsonValues.Tagged("Prefab", Fields(("caminho", Id(prefab)), ("params", DynamicMap(parameters))))),
            ("ponto", point),
            ("tags", (tags ?? []).ToArray()));

    /// <summary>Cria uma cópia de uma entidade existente (que pode estar escondida, como modelo).</summary>
    public static Effect CreateCopy(string id, string model, Vec3 point, IEnumerable<string>? tags = null) =>
        Make(
            "Criar",
            ("id", Id(id)),
            ("modelo", JsonValues.Tagged("Entidade", Fields(("id", Id(model))))),
            ("ponto", point),
            ("tags", (tags ?? []).ToArray()));

    /// <summary>Tira a entidade do mundo de vez.</summary>
    public static Effect Remove(string entity) => Make("Remover", ("entidade", Id(entity)));

    /// <summary>Tira a entidade do mundo, guardando-a para <see cref="ShowEntity"/>.</summary>
    public static Effect HideEntity(string entity) => Make("Esconder", ("entidade", Id(entity)));

    /// <summary>Devolve ao mundo uma entidade escondida.</summary>
    public static Effect ShowEntity(string entity) => Make("Mostrar", ("entidade", Id(entity)));

    /// <summary>Leva a entidade a um ponto na hora.</summary>
    public static Effect Move(string entity, Vec3 point) => Make("Mover", ("entidade", Id(entity)), ("ponto", point));

    /// <summary>Leva a entidade a um ponto em linha reta, no tempo dado (portas, comportas, elevadores).</summary>
    public static Effect Slide(string entity, Vec3 point, float seconds) =>
        Make("Deslizar", ("entidade", Id(entity)), ("ponto", point), ("segundos", seconds));

    /// <summary>Manda uma ação nomeada para a entidade.</summary>
    public static Effect Action(string entity, string action, float value = 1f) =>
        Make("Acao", ("entidade", Id(entity)), ("acao", Id(action)), ("valor", value));

    /// <summary>Toca uma animação.</summary>
    public static Effect Animate(string entity, string clip, float weight = 1f, float speed = 1f, bool loop = false) =>
        Make("Animar", ("entidade", Id(entity)), ("clipe", Id(clip)), ("peso", weight), ("velocidade", speed), ("repetir", loop));

    /// <summary>Expressão facial (<c>sorriso</c>, <c>medo</c>...).</summary>
    public static Effect Expression(string entity, string expression, float intensity = 1f, float durationS = 0f) =>
        Make("Expressao", ("entidade", Id(entity)), ("expressao", Id(expression)), ("intensidade", intensity), ("duracao_s", durationS));

    // ---- vida e combate

    /// <summary>Mata a entidade.</summary>
    public static Effect Kill(string entity = Actor) => Make("Matar", ("entidade", Id(entity)));

    /// <summary>Tira vida direto, sem resistência, equipe nem invulnerabilidade (para passar por elas, <see cref="Hurt"/>).</summary>
    public static Effect Damage(float amount, string entity = Actor) => Make("Dano", ("entidade", Id(entity)), ("quantidade", amount));

    /// <summary>Fere, passando por resistência, equipe e invulnerabilidade.</summary>
    /// <param name="amount">Quanto, antes da resistência.</param>
    /// <param name="entity">Quem sofre.</param>
    /// <param name="type">Tipo de dano.</param>
    /// <param name="author">Quem causou (vazio = ninguém).</param>
    public static Effect Hurt(float amount, string entity = Actor, string type = "fisico", string author = "") =>
        Make("Ferir", ("entidade", Id(entity)), ("quantidade", amount), ("tipo", Id(type)), ("autor", author));

    /// <summary>Devolve vida.</summary>
    public static Effect Heal(float amount, string entity = Actor) => Make("Curar", ("entidade", Id(entity)), ("quantidade", amount));

    /// <summary>Torna invulnerável por um tempo.</summary>
    public static Effect Invulnerable(float seconds, string entity = Actor) =>
        Make("Invulneravel", ("entidade", Id(entity)), ("segundos", seconds));

    /// <summary>Manda atacar com a arma empunhada.</summary>
    /// <param name="entity">Quem ataca.</param>
    /// <param name="target">Em quem (vazio = para onde está olhando).</param>
    public static Effect Attack(string entity = Actor, string target = "") => Make("Atacar", ("entidade", Id(entity)), ("alvo", target));

    /// <summary>Empunha uma arma (acrescenta à lista de quem não a tem).</summary>
    public static Effect Equip(string weapon, string entity = Actor) => Make("Equipar", ("entidade", Id(entity)), ("arma", Id(weapon)));

    /// <summary>Põe um estado passageiro declarado na cena (<c>queimando</c>, <c>lento</c>...); de novo, recomeça a contagem.</summary>
    /// <param name="status">Id do estado.</param>
    /// <param name="entity">Quem.</param>
    /// <param name="seconds">Duração (nulo = a do estado).</param>
    public static Effect ApplyStatus(string status, string entity = Actor, float? seconds = null) => seconds is { } s
        ? Make("AplicarEstado", ("entidade", Id(entity)), ("estado", Id(status)), ("segundos", s))
        : Make("AplicarEstado", ("entidade", Id(entity)), ("estado", Id(status)));

    /// <summary>Tira um estado passageiro antes da hora.</summary>
    public static Effect RemoveStatus(string status, string entity = Actor) =>
        Make("TirarEstado", ("entidade", Id(entity)), ("estado", Id(status)));

    /// <summary>Empurra para a frente por um tempo (turbo de carro, corrente de ar).</summary>
    /// <param name="acceleration">Aceleração, m/s².</param>
    /// <param name="seconds">Por quanto tempo.</param>
    /// <param name="entity">Quem.</param>
    public static Effect Boost(float acceleration, float seconds, string entity = Actor) =>
        Make("Turbo", ("entidade", Id(entity)), ("aceleracao", acceleration), ("segundos", seconds));

    /// <summary>Treme a câmera do jogador (só apresentação).</summary>
    /// <param name="strength">Força, 0..1.</param>
    /// <param name="seconds">Por quanto tempo.</param>
    public static Effect Shake(float strength, float seconds = 0.3f) => Make("Tremer", ("forca", strength), ("segundos", seconds));

    /// <summary>Tira as partículas de uma região.</summary>
    /// <param name="region">Gatilho, sensor ou região.</param>
    /// <param name="material">Só deste material (vazio = todos).</param>
    public static Effect ClearParticles(string region, string material = "") =>
        Make("TirarParticulas", ("regiao", Id(region)), ("material", material));

    /// <summary>Empurra uma entidade, somando velocidade.</summary>
    public static Effect Push(Vec3 velocity, string entity = Actor) => Make("Empurrar", ("entidade", Id(entity)), ("velocidade", velocity));

    /// <summary>Explode num ponto.</summary>
    public static Effect ExplodeAt(Vec3 point, Explosion? explosion = null) =>
        Make("Explodir", ("ponto", point), ("explosao", (explosion ?? new Explosion()).ToNode()));

    /// <summary>Explode onde está uma entidade, com deslocamento opcional.</summary>
    public static Effect ExplodeOn(string entity, Explosion? explosion = null, Vec3 offset = default) =>
        Make("Explodir", ("entidade", Id(entity)), ("ponto", offset), ("explosao", (explosion ?? new Explosion()).ToNode()));

    /// <summary>Avisa inimigos sobre uma entidade, que eles passam a perseguir.</summary>
    /// <param name="entity">Quem perseguir.</param>
    /// <param name="group">Grupo avisado (vazio = todos).</param>
    public static Effect Alert(string entity = Actor, string group = "") => Make("Alertar", ("grupo", group), ("entidade", Id(entity)));

    // ---- interface, som e fase

    /// <summary>Mostra uma tela.</summary>
    public static Effect ShowScreen(string screen, IReadOnlyDictionary<string, object?>? data = null) =>
        Make("MostrarTela", ("tela", Id(screen)), ("dados", DynamicMap(data)));

    /// <summary>Esconde uma tela.</summary>
    public static Effect HideScreen(string screen) => Make("EsconderTela", ("tela", Id(screen)));

    /// <summary>Toca um som: de uma entidade, de um ponto ou, sem os dois, sem posição.</summary>
    public static Effect PlaySound(string sound, string entity = "", Vec3? point = null, float volume = 1f, float pitch = 1f) =>
        Make("TocarSom", ("som", Id(sound)), ("entidade", entity), ("ponto", point), ("volume", volume), ("tom", pitch));

    /// <summary>Para um som que repete.</summary>
    public static Effect StopSound(string sound, string entity = "") => Make("PararSom", ("som", Id(sound)), ("entidade", entity));

    /// <summary>Força um estado de música (nulo = volta às regras).</summary>
    public static Effect Music(string? state) => Make("Musica", ("estado", state));

    /// <summary>Grava um checkpoint.</summary>
    public static Effect Checkpoint(string id) => Make("Checkpoint", ("id", Id(id)));

    /// <summary>Encerra a fase com vitória.</summary>
    public static Effect Win(string reason = "", LevelExit? exit = null) =>
        Make("Vencer", ("motivo", reason), ("saida", (exit ?? new LevelExit()).ToNode()));

    /// <summary>Encerra a fase com derrota.</summary>
    public static Effect Lose(string reason = "", LevelExit? exit = null) =>
        Make("Perder", ("motivo", reason), ("saida", (exit ?? new LevelExit()).ToNode()));

    /// <summary>Conclui um objetivo.</summary>
    public static Effect CompleteObjective(string id) => Make("ConcluirObjetivo", ("id", Id(id)));

    /// <summary>Falha um objetivo.</summary>
    public static Effect FailObjective(string id) => Make("FalharObjetivo", ("id", Id(id)));

    /// <summary>Liga ou desliga um gatilho.</summary>
    public static Effect SetTrigger(string id, bool active) => Make("AtivarGatilho", ("id", Id(id)), ("ativo", active));

    /// <summary>Leva uma máquina de estados a um estado.</summary>
    public static Effect GoTo(string machine, string state) => Make("IrPara", ("maquina", Id(machine)), ("estado", Id(state)));

    /// <summary>Soma (ou tira, com valor negativo) de uma necessidade.</summary>
    public static Effect RestoreNeed(string need, float amount) => Make("Repor", ("necessidade", Id(need)), ("quantidade", amount));

    /// <summary>Larga uma corrida.</summary>
    public static Effect StartRace(string race) => Make("Largar", ("corrida", Id(race)));

    // ---- partículas

    /// <summary>Solta partículas de um material numa esfera.</summary>
    /// <param name="material">Material.</param>
    /// <param name="point">Centro, m.</param>
    /// <param name="radius">Raio da esfera, m.</param>
    /// <param name="count">Quantidade.</param>
    /// <param name="size">Raio de cada partícula, m.</param>
    /// <param name="velocity">Velocidade, m/s.</param>
    /// <param name="temperature">Temperatura, °C (nulo = ambiente).</param>
    public static Effect EmitParticles(string material, Vec3 point, float radius, uint count, float size = 0.05f, Vec3 velocity = default, float? temperature = null) =>
        Make(
            "EmitirParticulas",
            ("material", Id(material)),
            ("ponto", point),
            ("raio", radius),
            ("quantidade", count),
            ("tamanho", size),
            ("velocidade", velocity),
            ("temperatura", temperature));

    /// <summary>Esquenta (ou esfria, com valor negativo) as partículas de uma região.</summary>
    /// <param name="region">Gatilho, checkpoint, sensor ou entidade com volume.</param>
    /// <param name="degrees">Graus somados, °C.</param>
    public static Effect Heat(string region, float degrees) => Make("Aquecer", ("regiao", Id(region)), ("graus", degrees));

    /// <summary>Liga ou desliga um emissor de efeito visual da cena.</summary>
    public static Effect SetEmitter(string entity, bool on = true) => Make("Emitir", ("entidade", Id(entity)), ("ligado", on));

    // ---- composição

    /// <summary>Efeitos condicionais (linguagem de condições, docs/CONTRACTS.md §9), decididos pelo núcleo na hora.</summary>
    public static Effect If(string condition, IEnumerable<Effect> then, IEnumerable<Effect>? otherwise = null)
    {
        ArgumentNullException.ThrowIfNull(then);
        return Make("Se", ("condicao", Id(condition)), ("entao", ToArray(then)), ("senao", ToArray(otherwise ?? [])));
    }

    /// <summary>Efeito a partir do JSON pronto (<c>{"Variante": {...}}</c>).</summary>
    /// <exception cref="ArgumentException">JSON inválido ou que não é variante.</exception>
    public static Effect Raw(string json) =>
        new(JsonValues.Parse(json) ?? throw new ArgumentException("JSON de efeito vazio", nameof(json)));

    /// <summary>JSON compacto do efeito.</summary>
    public string ToJson() => _json.ToJsonString(JsonValues.Compact);

    /// <summary>O JSON.</summary>
    public override string ToString() => ToJson();

    internal static JsonArray ToArray(IEnumerable<Effect> effects)
    {
        var array = new JsonArray();
        foreach (var effect in effects)
        {
            ArgumentNullException.ThrowIfNull(effect);
            array.Add(effect._json.DeepClone());
        }

        return array;
    }

    /// <summary>Objeto JSON; campos nulos ficam de fora (o serde usa o padrão deles).</summary>
    internal static JsonObject Fields(params (string Key, object? Value)[] fields)
    {
        var obj = new JsonObject();
        foreach (var (key, value) in fields)
        {
            if (value is not null)
            {
                obj[key] = value is JsonNode node ? node : JsonValues.ToNode(value);
            }
        }

        return obj;
    }

    internal static JsonNode Transition(float seconds) => seconds > 0f
        ? JsonValues.Tagged("Smooth", new JsonObject { ["duration_s"] = seconds })
        : JsonValues.Tagged("Cut", null);

    private static Effect Make(string variant, params (string Key, object? Value)[] fields) =>
        new(JsonValues.Tagged(variant, Fields(fields)));

    private static string Id(string value)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(value);
        return value;
    }

    private static JsonObject DynamicMap(IReadOnlyDictionary<string, object?>? map)
    {
        var obj = new JsonObject();
        foreach (var (key, value) in map ?? new Dictionary<string, object?>())
        {
            if (value is not null)
            {
                obj[key] = Dynamic(value);
            }
        }

        return obj;
    }

    /// <summary>Campo do tipo <c>Value</c>: nele um vetor é <c>{"x", "y", "z"}</c>, porque <c>[x, y, z]</c> vira lista.</summary>
    private static JsonNode? Dynamic(object? value) => value switch
    {
        Vec3 v => new JsonObject { ["x"] = v.X, ["y"] = v.Y, ["z"] = v.Z },
        IEnumerable<Vec3> list => new JsonArray([.. list.Select(v => Dynamic(v))]),
        _ => JsonValues.ToNode(value),
    };
}
