// Leva a vida do Senhor da Guerra para `chefe_vida` (0 a 100), que ui/chefe.ui.ron mostra no alto da tela enquanto a luta
// dura. Outro chefe: mude o id, ou crie uma cópia com outra variável.
using Evengia.Sdk;

namespace MedalhaoDoVale;

[Script("barra_do_chefe")]
public sealed class BarraDoChefe : GameScript
{
    private const string Chefe = "senhor";
    private const string Variavel = "chefe_vida";

    private int _mostrado;

    public override void OnStart(ScriptContext ctx) => _mostrado = ctx.Vars.Get(Variavel, 0);

    public override void OnTick(ScriptContext ctx, float dt)
    {
        if (ctx.Ticks % 10 != 0)
        {
            return;
        }

        var vida = 0;
        if (ctx.Vars.Get("luta_chefe", false) && ctx.Entities.Find(Chefe) is { Alive: true })
        {
            // Arredonda para cima: a barra só zera quando ele morre.
            vida = (int)MathF.Ceiling(ctx.Weapons.State(Chefe).HealthFraction * 100f);
        }

        if (vida != _mostrado)
        {
            _mostrado = vida;
            ctx.Vars.Set(Variavel, vida);
        }
    }
}
