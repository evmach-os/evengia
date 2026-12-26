using Proto = Evengia.Protocol.V1;

namespace Evengia.Sdk;

/// <summary>Pilha de itens.</summary>
/// <param name="Item">Item.</param>
/// <param name="Count">Quantidade.</param>
public sealed record ItemStack(string Item, uint Count);

/// <summary>Receita, com a situação de quem perguntou.</summary>
/// <param name="Id">Id.</param>
/// <param name="Name">Nome.</param>
/// <param name="Available">Dá para fazer agora.</param>
/// <param name="Reason">Por que não (vazio se dá).</param>
public sealed record Recipe(string Id, string Name, bool Available, string Reason);

/// <summary>Oferta de uma loja.</summary>
/// <param name="Item">Item.</param>
/// <param name="Name">Nome do item.</param>
/// <param name="BuyPrice">Preço para comprar da loja (nulo = ela não vende).</param>
/// <param name="SellPrice">Preço que a loja paga (nulo = ela não compra).</param>
/// <param name="Stock">Estoque (nulo = infinito).</param>
public sealed record ShopOffer(string Item, string Name, int? BuyPrice, int? SellPrice, int? Stock);

/// <summary>Loja vista por um comprador.</summary>
/// <param name="Id">Id.</param>
/// <param name="Name">Nome.</param>
/// <param name="Balance">Dinheiro do comprador.</param>
/// <param name="Offers">Ofertas.</param>
public sealed record Shop(string Id, string Name, uint Balance, IReadOnlyList<ShopOffer> Offers)
{
    // No contrato, -1 = não se aplica.
    internal static Shop FromProto(Proto.Shop s) => new(
        s.Id,
        s.Name,
        s.Balance,
        s.Offers.Select(o => new ShopOffer(o.Item, o.Name, o.Buy < 0 ? null : o.Buy, o.Sell < 0 ? null : o.Sell, o.Stock < 0 ? null : o.Stock)).ToList().AsReadOnly());
}

/// <summary>Itens: inventário, uso, fabricação, lojas e construção.</summary>
public sealed class ItemsApi
{
    private readonly EngineClient _engine;

    internal ItemsApi(EngineClient engine) => _engine = engine;

    /// <summary>Inventário de uma entidade, pilha por pilha.</summary>
    public IReadOnlyList<ItemStack> Inventory(string entity) =>
        ToList(_engine.Call(o => _engine.GameplayRpc.GetInventory(GameplayCalls.Entity(entity), o), $"ler o inventário de \"{entity}\"", GameplayCalls.Service));

    /// <summary>Versão assíncrona de <see cref="Inventory"/>.</summary>
    public async Task<IReadOnlyList<ItemStack>> InventoryAsync(string entity, CancellationToken ct = default) =>
        ToList(await _engine.CallAsync(o => _engine.GameplayRpc.GetInventoryAsync(GameplayCalls.Entity(entity), o), $"ler o inventário de \"{entity}\"", ct, GameplayCalls.Service).ConfigureAwait(false));

    /// <summary>Quantos desse item a entidade tem, somando as pilhas.</summary>
    public long Count(string entity, string item) =>
        Inventory(entity).Where(s => string.Equals(s.Item, item, StringComparison.Ordinal)).Sum(s => (long)s.Count);

    /// <summary>Dá itens (ou tira, com quantidade negativa); o valor da resposta é o novo total.</summary>
    public CommandResult Give(string entity, string item, int count = 1) =>
        _engine.Command("jogo.dar_item", string.Empty, Name(entity), ("item", Name(item)), ("quantidade", count));

    /// <summary>Versão assíncrona de <see cref="Give"/>.</summary>
    public Task<CommandResult> GiveAsync(string entity, string item, int count = 1, CancellationToken ct = default) =>
        _engine.CommandAsync(ct, "jogo.dar_item", string.Empty, Name(entity), ("item", Name(item)), ("quantidade", count));

    /// <summary>Usa um item do inventário.</summary>
    public CommandResult Use(string entity, string item) =>
        _engine.Command("jogo.usar_item", Name(entity), string.Empty, ("item", Name(item)));

    /// <summary>Versão assíncrona de <see cref="Use"/>.</summary>
    public Task<CommandResult> UseAsync(string entity, string item, CancellationToken ct = default) =>
        _engine.CommandAsync(ct, "jogo.usar_item", Name(entity), string.Empty, ("item", Name(item)));

    /// <summary>Receitas, dizendo quais a entidade pode fazer agora.</summary>
    public IReadOnlyList<Recipe> Recipes(string entity) =>
        ToList(_engine.Call(o => _engine.GameplayRpc.GetRecipes(GameplayCalls.Entity(entity), o), "ler as receitas", GameplayCalls.Service));

    /// <summary>Versão assíncrona de <see cref="Recipes"/>.</summary>
    public async Task<IReadOnlyList<Recipe>> RecipesAsync(string entity, CancellationToken ct = default) =>
        ToList(await _engine.CallAsync(o => _engine.GameplayRpc.GetRecipesAsync(GameplayCalls.Entity(entity), o), "ler as receitas", ct, GameplayCalls.Service).ConfigureAwait(false));

    /// <summary>Fabrica uma receita. Se ela leva tempo, o item sai depois, com o evento <c>craft.done</c>.</summary>
    public CommandResult Craft(string entity, string recipe) =>
        _engine.Command("jogo.fabricar", Name(entity), string.Empty, ("receita", Name(recipe)));

    /// <summary>Versão assíncrona de <see cref="Craft"/>.</summary>
    public Task<CommandResult> CraftAsync(string entity, string recipe, CancellationToken ct = default) =>
        _engine.CommandAsync(ct, "jogo.fabricar", Name(entity), string.Empty, ("receita", Name(recipe)));

    /// <summary>Ofertas de uma loja e o dinheiro do comprador.</summary>
    public Shop Shop(string shop, string buyer) =>
        Sdk.Shop.FromProto(_engine.Call(o => _engine.GameplayRpc.GetShop(ShopRequest(shop, buyer), o), $"ler a loja \"{shop}\"", GameplayCalls.Service));

    /// <summary>Versão assíncrona de <see cref="Shop"/>.</summary>
    public async Task<Shop> ShopAsync(string shop, string buyer, CancellationToken ct = default) =>
        Sdk.Shop.FromProto(await _engine.CallAsync(o => _engine.GameplayRpc.GetShopAsync(ShopRequest(shop, buyer), o), $"ler a loja \"{shop}\"", ct, GameplayCalls.Service).ConfigureAwait(false));

    /// <summary>Compra de uma loja.</summary>
    public CommandResult Buy(string buyer, string shop, string item, int count = 1) => _engine.Command("jogo.comprar", Name(buyer), string.Empty, Trade(shop, item, count));

    /// <summary>Versão assíncrona de <see cref="Buy"/>.</summary>
    public Task<CommandResult> BuyAsync(string buyer, string shop, string item, int count = 1, CancellationToken ct = default) =>
        _engine.CommandAsync(ct, "jogo.comprar", Name(buyer), string.Empty, Trade(shop, item, count));

    /// <summary>Vende para uma loja.</summary>
    public CommandResult Sell(string seller, string shop, string item, int count = 1) => _engine.Command("jogo.vender", Name(seller), string.Empty, Trade(shop, item, count));

    /// <summary>Versão assíncrona de <see cref="Sell"/>.</summary>
    public Task<CommandResult> SellAsync(string seller, string shop, string item, int count = 1, CancellationToken ct = default) =>
        _engine.CommandAsync(ct, "jogo.vender", Name(seller), string.Empty, Trade(shop, item, count));

    /// <summary>Constrói, gastando os itens da construção.</summary>
    /// <param name="builder">Quem constrói.</param>
    /// <param name="construction">Construção declarada na cena.</param>
    /// <param name="point">Onde, m.</param>
    /// <param name="yawDegrees">Guinada em torno de Y, graus.</param>
    public CommandResult Build(string builder, string construction, Vec3 point, float yawDegrees = 0f) =>
        _engine.Command("jogo.construir", Name(builder), string.Empty, Construction(construction, point, yawDegrees));

    /// <summary>Versão assíncrona de <see cref="Build"/>.</summary>
    public Task<CommandResult> BuildAsync(string builder, string construction, Vec3 point, float yawDegrees = 0f, CancellationToken ct = default) =>
        _engine.CommandAsync(ct, "jogo.construir", Name(builder), string.Empty, Construction(construction, point, yawDegrees));

    private static (string, object?)[] Trade(string shop, string item, int count)
    {
        ArgumentOutOfRangeException.ThrowIfNegativeOrZero(count);
        return [("loja", Name(shop)), ("item", Name(item)), ("quantidade", count)];
    }

    private static (string, object?)[] Construction(string construction, Vec3 point, float yawDegrees) =>
        [("construcao", Name(construction)), ("ponto", point), ("guinada", yawDegrees)];

    private static Proto.ShopRequest ShopRequest(string shop, string buyer) => new() { Shop = Name(shop), Buyer = Name(buyer) };

    private static string Name(string value)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(value);
        return value;
    }

    private static IReadOnlyList<ItemStack> ToList(Proto.Inventory inventory) =>
        inventory.Items.Select(i => new ItemStack(i.Item, i.Count)).ToList().AsReadOnly();

    private static IReadOnlyList<Recipe> ToList(Proto.RecipeList list) =>
        list.Recipes.Select(r => new Recipe(r.Id, r.Name, r.Available, r.Reason)).ToList().AsReadOnly();
}
