// Exemplo: conta os ticks e grava o total na variável de jogo "ticks_contados" (a cena, a UI e as condições
// enxergam: var("ticks_contados") > 600). Depois de uma recarga a quente, continua de onde parou.
using Evengia.Sdk;

namespace Exemplos;

[Script("contador", Order = -10)]
public sealed class Contador : GameScript
{
    private long _ticks;
    private double _tempo;

    public override void OnStart(ScriptContext ctx)
    {
        _ticks = ctx.Vars.Get("ticks_contados", 0L);
        _tempo = ctx.Vars.Get("tempo_contado", 0.0);
        ctx.Log.Info($"contador começou em {_ticks} ticks");
    }

    public override void OnTick(ScriptContext ctx, float dt)
    {
        _ticks++;
        _tempo += dt;
        if (_ticks % 60 == 0)
        {
            ctx.Vars.Set("ticks_contados", _ticks);
            ctx.Vars.Set("tempo_contado", Math.Round(_tempo, 3));
        }

        if (_ticks % 600 == 0)
        {
            ctx.Log.Info($"{_ticks} ticks ({_tempo:0.0} s simulados)");
        }
    }

    public override void OnStop(ScriptContext ctx)
    {
        // Grava o valor final para a próxima versão continuar a contagem (se o núcleo ainda estiver no ar).
        try
        {
            ctx.Vars.Set("ticks_contados", _ticks);
            ctx.Vars.Set("tempo_contado", Math.Round(_tempo, 3));
        }
        catch (EngineException ex) when (ex.IsTransient)
        {
        }
    }
}
