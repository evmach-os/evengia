// Exemplo: uma torre que atira no inimigo mais próximo que ela consegue ver. Dano, munição, cadência e recarga são
// da arma declarada nas regras; o script só escolhe o alvo e manda atacar.
using Evengia.Sdk;

namespace Exemplos;

[Script("torre_vigia")]
public sealed class TorreVigia : GameScript
{
    private const string Torre = "torre1";
    private const string Etiqueta = "inimigo";
    private const float Alcance = 15f;

    private string _alvo = string.Empty;

    public override void OnTick(ScriptContext ctx, float dt)
    {
        // 10 vezes por segundo (60 ticks/s) basta para mirar.
        if (ctx.Ticks % 6 != 0 || ctx.Entities.Find(Torre) is not { Alive: true } torre)
        {
            return;
        }

        var boca = torre.Position + (Vec3.Up * 0.5f);
        var alvo = ctx.Physics.OverlapSphere(boca, Alcance, Etiqueta)
            .Select(ctx.Entities.Find)
            .OfType<Entity>()
            .Where(e => e.Alive && EstaVendo(ctx, boca, e))
            .OrderBy(e => Vec3.Distance(boca, e.Position))
            .ThenBy(e => e.Id, StringComparer.Ordinal)
            .FirstOrDefault();

        var id = alvo?.Id ?? string.Empty;
        if (id != _alvo)
        {
            _alvo = id;
            ctx.Log.Info(id.Length > 0 ? $"mirando em {id}" : "sem alvo");
        }

        // É um pedido: se a arma estiver em cadência ou recarga, não dispara agora, e o próximo tenta de novo.
        if (alvo is not null)
        {
            ctx.Ai.Attack(Torre, alvo.Id);
        }
    }

    private static bool EstaVendo(ScriptContext ctx, Vec3 boca, Entity inimigo)
    {
        var peito = inimigo.Position + (Vec3.Up * 0.9f);
        return ctx.Physics.Raycast(boca, peito - boca, Alcance, Torre)?.Entity == inimigo.Id;
    }
}
