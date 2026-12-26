// O mercador chama quem passa perto da banca, no máximo uma vez a cada 20 s, e o texto depende do que o jogador tem.
// Bom ponto de partida para outro NPC: troque o id, o alcance e as frases.
using Evengia.Sdk;

namespace MedalhaoDoVale;

[Script("mercador_chama")]
public sealed class MercadorChama : GameScript
{
    private const string Mercador = "mercador";
    private const string Jogador = "jogador";
    private const float Perto = 6f;
    private const double IntervaloS = 20.0;

    private double _proxima;

    public override void OnTick(ScriptContext ctx, float dt)
    {
        // Duas consultas por segundo bastam para notar alguém andando.
        if (ctx.Ticks % 30 != 0
            || ctx.Time < _proxima
            || ctx.Entities.Find(Mercador) is not { } mercador
            || ctx.Entities.Find(Jogador) is not { Alive: true } jogador
            || Vec3.Distance(mercador.Position, jogador.Position) > Perto)
        {
            return;
        }

        _proxima = ctx.Time + IntervaloS;
        var frase = ctx.Items.Count(Jogador, "arco") == 0
            ? "Arco bom, vinte moedas! Dá para resolver de longe."
            : "Flecha acaba rápido, hein? Leve mais umas.";
        ctx.Entities.Animate(Mercador, "acenar");
        ctx.Game.Say(Mercador, frase, listener: Jogador, durationS: 2.5f);
    }
}
