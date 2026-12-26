using Proto = Evengia.Protocol.V1;

namespace Evengia.Sdk;

/// <summary>Estado de combate de uma entidade.</summary>
/// <param name="Entity">Entidade.</param>
/// <param name="Health">Vida.</param>
/// <param name="MaxHealth">Vida máxima.</param>
/// <param name="Weapon">Arma empunhada (vazio = nenhuma).</param>
/// <param name="WeaponName">Nome da arma para exibir.</param>
/// <param name="Magazine">Tiros no pente (nulo = a arma não gasta munição).</param>
/// <param name="Reserve">Munição na reserva (nulo = infinita).</param>
/// <param name="Reload">Andamento da recarga, 0..1 (nulo = não está recarregando).</param>
/// <param name="Invulnerable">Não sofre dano agora.</param>
/// <param name="Weapons">Armas disponíveis, na ordem de troca.</param>
public sealed record CombatState(
    string Entity,
    float Health,
    float MaxHealth,
    string Weapon,
    string WeaponName,
    int? Magazine,
    int? Reserve,
    float? Reload,
    bool Invulnerable,
    IReadOnlyList<string> Weapons)
{
    /// <summary>Fração da vida, 0..1.</summary>
    public float HealthFraction => MaxHealth > 0f ? Math.Clamp(Health / MaxHealth, 0f, 1f) : 0f;

    /// <summary>Está recarregando?</summary>
    public bool IsReloading => Reload is not null;

    // No contrato, -1 = não se aplica.
    internal static CombatState FromProto(Proto.CombatState c) => new(
        c.Entity,
        c.Health,
        c.MaxHealth,
        c.Weapon,
        c.WeaponName,
        c.Magazine < 0 ? null : c.Magazine,
        c.Reserve < 0 ? null : c.Reserve,
        c.Reload < 0f ? null : c.Reload,
        c.Invulnerable,
        c.Weapons.ToList().AsReadOnly());
}

/// <summary>Combate: atacar, recarregar, empunhar, ferir e ler o estado de quem luta.</summary>
public sealed class WeaponsApi
{
    private readonly EngineClient _engine;

    internal WeaponsApi(EngineClient engine) => _engine = engine;

    /// <summary>Vida, arma, munição e recarga de uma entidade.</summary>
    public CombatState State(string entity) =>
        CombatState.FromProto(_engine.Call(o => _engine.GameplayRpc.GetCombat(GameplayCalls.Entity(entity), o), $"ler o combate de \"{entity}\"", GameplayCalls.Service));

    /// <summary>Versão assíncrona de <see cref="State"/>.</summary>
    public async Task<CombatState> StateAsync(string entity, CancellationToken ct = default) =>
        CombatState.FromProto(await _engine.CallAsync(o => _engine.GameplayRpc.GetCombatAsync(GameplayCalls.Entity(entity), o), $"ler o combate de \"{entity}\"", ct, GameplayCalls.Service).ConfigureAwait(false));

    /// <summary>
    /// Pede um ataque com a arma empunhada. O aceite é do pedido: o núcleo o resolve no passo seguinte, e a arma pode
    /// não disparar (cadência, recarga, pente vazio). O que houve vem nos eventos <c>combat.attack</c>,
    /// <c>combat.dry</c> e <c>combat.hit</c>, e em <see cref="State"/>.
    /// </summary>
    /// <param name="attacker">Quem ataca.</param>
    /// <param name="target">Em quem (vazio = para onde está olhando).</param>
    public CommandResult Attack(string attacker, string target = "") => _engine.Command("jogo.atacar", Who(attacker), target);

    /// <summary>Versão assíncrona de <see cref="Attack"/>.</summary>
    public Task<CommandResult> AttackAsync(string attacker, string target = "", CancellationToken ct = default) =>
        _engine.CommandAsync(ct, "jogo.atacar", Who(attacker), target);

    /// <summary>Começa a recarregar a arma empunhada (recusado se não precisa ou não há munição).</summary>
    public CommandResult Reload(string entity) => Started(_engine.Command("jogo.recarregar", Who(entity), string.Empty));

    /// <summary>Versão assíncrona de <see cref="Reload"/>.</summary>
    public async Task<CommandResult> ReloadAsync(string entity, CancellationToken ct = default) =>
        Started(await _engine.CommandAsync(ct, "jogo.recarregar", Who(entity), string.Empty).ConfigureAwait(false));

    /// <summary>Empunha uma arma.</summary>
    public CommandResult Equip(string entity, string weapon) => _engine.Command("jogo.equipar", Who(entity), string.Empty, ("arma", weapon));

    /// <summary>Versão assíncrona de <see cref="Equip"/>.</summary>
    public Task<CommandResult> EquipAsync(string entity, string weapon, CancellationToken ct = default) =>
        _engine.CommandAsync(ct, "jogo.equipar", Who(entity), string.Empty, ("arma", weapon));

    /// <summary>Fere uma entidade, passando por resistência, equipe e invulnerabilidade.</summary>
    /// <param name="entity">Quem sofre.</param>
    /// <param name="amount">Quanto, antes da resistência.</param>
    /// <param name="author">Quem causou (vazio = ninguém).</param>
    /// <param name="type">Tipo de dano.</param>
    public void Hurt(string entity, float amount, string author = "", string type = "fisico") =>
        Effects.Run(Effect.Hurt(amount, entity, type, author));

    /// <summary>Versão assíncrona de <see cref="Hurt"/>.</summary>
    public Task HurtAsync(string entity, float amount, string author = "", string type = "fisico", CancellationToken ct = default) =>
        Effects.RunAsync([Effect.Hurt(amount, entity, type, author)], ct: ct);

    /// <summary>Devolve vida a uma entidade.</summary>
    public void Heal(string entity, float amount) => Effects.Run(Effect.Heal(amount, entity));

    /// <summary>Versão assíncrona de <see cref="Heal"/>.</summary>
    public Task HealAsync(string entity, float amount, CancellationToken ct = default) =>
        Effects.RunAsync([Effect.Heal(amount, entity)], ct: ct);

    private EffectsApi Effects => new(_engine);

    /// <summary>O núcleo responde a recarga desnecessária ou sem munição com o valor falso, não com um erro.</summary>
    private static CommandResult Started(CommandResult reply) => reply is { Ok: true, Value: false }
        ? reply with { Ok = false, Error = "a arma não precisa de recarga ou não há munição" }
        : reply;

    private static string Who(string entity)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(entity);
        return entity;
    }
}
