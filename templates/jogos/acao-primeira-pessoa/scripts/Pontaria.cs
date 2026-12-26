// Conta tiros, acertos e abates da Lia e guarda nas variáveis `tiros`, `acertos`, `abates` e `precisao` (0 a 100), que
// qualquer tela lê como ${var.precisao}. Só observa: a fase é a mesma sem este script.
using Evengia.Sdk;

namespace PostoAvancado;

[Script("pontaria")]
public sealed class Pontaria : GameScript
{
    private const string Jogador = "jogador";

    private long _tiros;
    private long _acertos;
    private long _abates;
    private bool _mudou;

    public override void OnStart(ScriptContext ctx) => Retomar(ctx);

    public override void OnEvent(ScriptContext ctx, GameEvent e)
    {
        // Voltar ao checkpoint devolve as variáveis ao que eram: a conta volta junto.
        if (e.Is("respawn"))
        {
            Retomar(ctx);
            return;
        }

        if (e.Is("combat.attack") && e.Source == Jogador)
        {
            _tiros++;
        }
        else if (e.Is("combat.hit") && e.Source == Jogador)
        {
            _acertos++;
        }
        else if (e.Is("entity.died") && e.Get("causa", string.Empty) == Jogador)
        {
            _abates++;
        }
        else
        {
            return;
        }

        _mudou = true;
    }

    public override void OnTick(ScriptContext ctx, float dt)
    {
        // Duas vezes por segundo basta: uma chamada por tiro de rifle seria desperdício.
        if (!_mudou || ctx.Ticks % 30 != 0)
        {
            return;
        }

        _mudou = false;
        ctx.Vars.Set("tiros", _tiros);
        ctx.Vars.Set("acertos", _acertos);
        ctx.Vars.Set("abates", _abates);

        // A escopeta acerta vários chumbos por tiro, por isso o teto de 100.
        ctx.Vars.Set("precisao", Math.Min(100L, _tiros == 0 ? 0 : 100 * _acertos / _tiros));
    }

    private void Retomar(ScriptContext ctx)
    {
        _tiros = ctx.Vars.Get("tiros", 0L);
        _acertos = ctx.Vars.Get("acertos", 0L);
        _abates = ctx.Vars.Get("abates", 0L);
        _mudou = false;
    }
}
