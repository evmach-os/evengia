// Mantém a variável "tempo_restante", que ui/cronometro.ui.ron mostra. A derrota por tempo é da cena
// (game.derrota "tempo"), então o jogo continua justo sem este script: só some o número da tela.
using Evengia.Sdk;

namespace ARepresa;

[Script("cronometro")]
public sealed class Cronometro : GameScript
{
    private long _ultimo = -1;

    public override void OnTick(ScriptContext ctx, float dt)
    {
        // "limite_s" só existe nas fases; no menu não há o que contar.
        if (ctx.Ticks % 10 != 0 || !ctx.Vars.TryGet<double>("limite_s", out var limite))
        {
            return;
        }

        // O relógio não volta quando a sala é reiniciada, e o da cena também não.
        var resta = (long)Math.Max(0.0, Math.Ceiling(limite - ctx.Time));
        if (resta != _ultimo)
        {
            _ultimo = resta;
            ctx.Vars.Set("tempo_restante", resta);
        }
    }

    public override void OnEvent(ScriptContext ctx, GameEvent e)
    {
        // Voltar ao checkpoint devolve a variável ao valor antigo: força a escrita no próximo tick.
        if (e.Is("respawn"))
        {
            _ultimo = -1;
        }
    }
}
