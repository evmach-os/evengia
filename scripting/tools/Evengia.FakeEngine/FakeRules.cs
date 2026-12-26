using N = System.Numerics.Vector3;

namespace Evengia.FakeEngine;

/// <summary>Arma: sem pente é corpo a corpo; <paramref name="Ammo"/> nulo é reserva infinita.</summary>
internal sealed record FakeWeapon(string Id, string Name, float Damage, string DamageType, float Range, float CooldownS, string Sound, int? Magazine = null, string? Ammo = null, float ReloadS = 0f);

internal sealed record FakeCost(string Item, uint Count);

/// <summary>Receita; <paramref name="Station"/> é a entidade de que é preciso estar perto.</summary>
internal sealed record FakeRecipe(string Id, string Name, IReadOnlyList<FakeCost> Costs, FakeCost Makes, string? Station = null);

/// <summary>Oferta: preço nulo = não vende (ou não compra); estoque nulo = infinito.</summary>
internal sealed record FakeOffer(string Item, string Name, int? Buy, int? Sell, int? Stock);

internal sealed record FakeShop(string Id, string Name, string Money, IReadOnlyList<FakeOffer> Offers);

internal sealed record FakeConstruction(string Id, string Name, IReadOnlyList<FakeCost> Costs);

internal sealed record FakeRace(string Id, uint Laps, double CountdownS, N[] Points, float PointRadius, float RivalSpeed);

internal sealed record FakeBinding(string Action, string Description, string[] Keys, string[] Buttons);

/// <summary>Regras de jogabilidade do mundo de demonstração.</summary>
internal static class FakeRules
{
    public const string RivalId = "rival1";
    public const string DefaultMusic = "exploracao";

    public static readonly SortedDictionary<string, FakeWeapon> Weapons = new(StringComparer.Ordinal)
    {
        ["espada"] = new("espada", "Espada", 25, "corte", 1.8f, 0.6f, "espada"),
        ["pistola"] = new("pistola", "Pistola", 20, "fisico", 60, 0.3f, "tiro", 12, "bala", 1.4f),
        ["torreta"] = new("torreta", "Torreta", 4, "fisico", 15, 0.5f, "tiro", 20, null, 2),
    };

    public static readonly SortedDictionary<string, FakeRecipe> Recipes = new(StringComparer.Ordinal)
    {
        ["balas"] = new("balas", "Balas", [new("pedra", 1)], new("bala", 6), "npc1"),
        ["tocha"] = new("tocha", "Tocha", [new("madeira", 2)], new("tocha", 1)),
    };

    public static readonly FakeShop Shop = new("ferreiro", "Loja do ferreiro", "moeda",
    [
        new("bala", "Bala", 2, 1, null),
        new("cantil", "Cantil", 4, 2, 3),
        new("madeira", "Madeira", null, 1, null),
        new("pocao", "Poção", 15, 7, 5),
        new("racao", "Ração", 5, 2, 10),
    ]);

    public static readonly SortedDictionary<string, FakeConstruction> Constructions = new(StringComparer.Ordinal)
    {
        ["fogueira"] = new("fogueira", "Fogueira", [new("madeira", 3)]),
        ["muro"] = new("muro", "Muro", [new("pedra", 4)]),
    };

    /// <summary>Passa pelo vaivém do jogador de demonstração, para a corrida andar sem ninguém jogando.</summary>
    public static readonly FakeRace Race = new("volta_da_vila", 3, 3, [new(-5, 0, 0), new(5, 0, 0)], 1.5f, 1.8f);

    public static readonly string[] Screens = ["corrida", "hud", "inventario", "loja", "pausa", "resultado"];

    public static readonly string[] LoopingSounds = ["alarme", "fogo", "motor"];

    public static readonly FakeBinding[] Bindings =
    [
        new("andar", "Andar", ["w", "a", "s", "d"], ["lx", "ly"]),
        new("pular", "Pular", ["espaco"], ["sul"]),
        new("interagir", "Interagir (pegar, falar, usar)", ["e"], ["oeste"]),
        new("atacar", "Atacar", [], ["esquerdo", "rb"]),
        new("mirar", "Mirar", [], ["direito", "lb"]),
        new("recarregar", "Recarregar", ["r"], ["norte"]),
        new("correr", "Correr", ["shift_esq"], ["l3"]),
        new("pausa", "Pausar o jogo", ["esc"], ["start"]),
    ];
}
