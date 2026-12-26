// Mantém a variável "hora_texto", que ui/relogio.ui.ron mostra, e avisa uma vez quando a fome ou a sede ficam baixas.
// O jogo funciona sem ele: só somem o relógio e os avisos.
using System.Globalization;
using Evengia.Sdk;

namespace IlhaDoSinal;

[Script("relogio_da_ilha")]
public sealed class RelogioDaIlha : GameScript
{
    private const string Jogador = "jogador";
    private const float Baixo = 0.25f;
    private const float Recuperado = 0.5f;

    private readonly HashSet<string> _avisadas = [];
    private string _ultimo = string.Empty;

    public override void OnTick(ScriptContext ctx, float dt)
    {
        // Algumas vezes por segundo basta.
        if (ctx.Ticks % 15 != 0 || ctx.Entities.Find(Jogador) is null)
        {
            return;
        }

        MostrarHora(ctx);
        AvisarNecessidades(ctx);
    }

    private void MostrarHora(ScriptContext ctx)
    {
        var hora = ctx.Sim.State().HourOfDay;
        // De dez em dez minutos: menos trocas de variável, e o texto não pisca.
        var minutos = (int)(hora * 6f) * 10;
        var noite = ctx.Vars.Get("noite", 0);
        var texto = string.Create(CultureInfo.InvariantCulture, $"{minutos / 60:00}:{minutos % 60:00}   Noite {noite} de 3");
        if (texto != _ultimo)
        {
            _ultimo = texto;
            ctx.Vars.Set("hora_texto", texto);
        }
    }

    private void AvisarNecessidades(ScriptContext ctx)
    {
        foreach (var n in ctx.Needs.List(Jogador))
        {
            // Histerese: avisa abaixo de 25% e só volta a avisar depois de passar de 50%.
            if (n.Fraction > Recuperado)
            {
                _avisadas.Remove(n.Id);
            }
            else if (n.Fraction < Baixo && _avisadas.Add(n.Id))
            {
                ctx.Game.Say(Jogador, $"{n.Name} em {n.Fraction * 100f:0}%.", durationS: 2f);
            }
        }
    }
}
