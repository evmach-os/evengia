// Dá uma dica quando a jogadora passa muito tempo numa sala: uma aos 60 s e outra, mais direta, aos 120 s.
// Para dar dicas a uma sala nova, acrescente uma linha em s_dicas com o número que o checkpoint grava em "sala".
using Evengia.Sdk;

namespace ARepresa;

[Script("dicas_da_sala")]
public sealed class DicasDaSala : GameScript
{
    private const string Jogador = "jogador";
    private const double Espera = 60.0;

    private static readonly Dictionary<long, string[]> s_dicas = new()
    {
        [1] = ["A água entra no tanque... e sai por algum lugar.", "Primeiro o ralo, depois o registro."],
        [2] = ["A placa diz quanto pesa cada silo.", "340 mais 690 dá pouco mais de uma tonelada."],
        [3] = ["A fornalha está fria. Vi lenha na entrada.", "Uma lenha não basta: o gelo pede duas."],
        [4] = ["Pouca água só faz fumaça.", "As duas cisternas juntas esfriam a lava."],
        [5] = ["A água da fonte cai pelo buraco da calha.", "A placa primeiro, a fonte depois."],
    };

    private long _sala = -1;
    private double _desde;
    private int _dadas;

    public override void OnTick(ScriptContext ctx, float dt)
    {
        if (ctx.Ticks % 30 != 0)
        {
            return;
        }

        var sala = ctx.Vars.Get("sala", 0L);
        if (sala != _sala)
        {
            _sala = sala;
            _desde = ctx.Time;
            _dadas = 0;
            return;
        }

        if (s_dicas.TryGetValue(sala, out var dicas) && _dadas < dicas.Length && ctx.Time - _desde > Espera * (_dadas + 1))
        {
            ctx.Game.Say(Jogador, dicas[_dadas], durationS: 4f);
            _dadas++;
        }
    }

    public override void OnEvent(ScriptContext ctx, GameEvent e)
    {
        // Outra cena começou: a contagem recomeça mesmo que o número da sala seja o mesmo.
        if (e.Is("scene.load"))
        {
            _sala = -1;
        }
    }
}
