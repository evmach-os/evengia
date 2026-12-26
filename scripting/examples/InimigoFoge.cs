// Exemplo: um inimigo que foge do jogador quando fica com pouca vida. A navegação do núcleo faz o caminho; quando ele
// chega ("nav.arrived"), o script escolhe um ponto mais longe enquanto o jogador estiver por perto.
using Evengia.Sdk;

namespace Exemplos;

[Script("inimigo_foge")]
public sealed class InimigoFoge : GameScript
{
    private const string Inimigo = "inimigo1";
    private const string Jogador = "jogador";
    private const float PoucaVida = 0.3f;
    private const float Fuga = 20f;

    private bool _fugindo;

    public override void OnTick(ScriptContext ctx, float dt)
    {
        if (_fugindo || ctx.Ticks % 15 != 0 || ctx.Entities.Find(Inimigo) is not { Alive: true })
        {
            return;
        }

        var combate = ctx.Weapons.State(Inimigo);
        if (combate.HealthFraction < PoucaVida)
        {
            _fugindo = true;
            ctx.Log.Info($"{Inimigo} está com {combate.Health:0} de vida e foge");
            Fugir(ctx);
        }
    }

    public override void OnEvent(ScriptContext ctx, GameEvent e)
    {
        if (_fugindo && e.Is("nav.arrived") && e.Source == Inimigo)
        {
            Fugir(ctx);
        }
    }

    private void Fugir(ScriptContext ctx)
    {
        if (ctx.Entities.Find(Inimigo) is not { Alive: true } inimigo || ctx.Entities.Find(Jogador) is not { } jogador)
        {
            return;
        }

        var longe = (inimigo.Position - jogador.Position) with { Y = 0f };
        if (longe.Length > Fuga)
        {
            // Já está seguro: descansa até o jogador chegar perto de novo.
            _fugindo = false;
            return;
        }

        var direcao = longe.Length > 0.1f ? longe.Normalized() : Vec3.Right;
        ctx.Ai.WalkTo(Inimigo, inimigo.Position + (direcao * Fuga), speed: 1.5f);
    }
}
