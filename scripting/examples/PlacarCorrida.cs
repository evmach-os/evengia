// Exemplo: larga a corrida e mostra posição, volta, tempo e pontos na HUD. A tela lê as variáveis (na *.ui.ron, os
// textos se ligam a corrida_posicao, corrida_volta, corrida_tempo e pontos); o script só as mantém em dia.
using System.Globalization;
using Evengia.Sdk;

namespace Exemplos;

[Script("placar_corrida")]
public sealed class PlacarCorrida : GameScript
{
    private const string Corrida = "volta_da_vila";
    private const string Jogador = "jogador";
    private const string Premiada = "corrida_premiada";

    private static readonly int[] s_pontos = [10, 6, 3];

    public override void OnStart(ScriptContext ctx)
    {
        ctx.Ui.Show("hud");

        // Largar de novo recomeça a corrida: depois de uma recarga do script, segue a que já está andando.
        if (ctx.Race.Find(Corrida) is not null)
        {
            return;
        }

        var largada = ctx.Race.Start(Corrida);
        ctx.Log.Info(largada.Ok ? "corrida largada" : $"não largou: {largada.Error}");
    }

    public override void OnTick(ScriptContext ctx, float dt)
    {
        if (ctx.Ticks % 10 != 0 || ctx.Vars.Get(Premiada, false))
        {
            return;
        }

        if (ctx.Race.Find(Corrida) is not { } corrida || corrida[Jogador] is not { } eu)
        {
            return;
        }

        ctx.Vars.Set("corrida_posicao", $"{eu.Place}/{corrida.Racers.Count}");
        ctx.Vars.Set("corrida_volta", $"{eu.Lap}/{corrida.Laps}");
        ctx.Vars.Set("corrida_tempo", corrida.CountdownS > 0
            ? string.Create(CultureInfo.InvariantCulture, $"{Math.Ceiling(corrida.CountdownS):0}")
            : string.Create(CultureInfo.InvariantCulture, $"{eu.FinishS ?? corrida.TimeS:0.0} s"));

        if (eu.Finished)
        {
            var pontos = eu.Place <= s_pontos.Length ? s_pontos[eu.Place - 1] : 1;
            var total = ctx.Vars.Add("pontos", pontos);
            ctx.Vars.Set(Premiada, true);
            ctx.Log.Info($"chegou em {eu.Place}º: +{pontos} pontos (total {total})");
        }
    }
}
