// Atalhos de sobrevivência: C abre a fabricação, F come, Q bebe do cantil e H usa uma bandagem (no controle, Y e
// direcional). As ações estão em controles.ron.
//
// Por que é script e não regra: as regras reagem ao tipo do evento, mas não ao nome da ação dentro dele, e "comer o que
// tiver" precisa escolher entre itens.
using Evengia.Sdk;

namespace IlhaDoSinal;

[Script("atalhos_da_naufraga")]
public sealed class AtalhosDaNaufraga : GameScript
{
    private const string Jogador = "jogador";

    // Do melhor para o pior: a sopa mata mais fome.
    private static readonly string[] s_comidas = ["sopa", "fruta"];

    public override void OnEvent(ScriptContext ctx, GameEvent e)
    {
        // Só o aperto do botão (valor 1); soltar também gera o evento, com valor 0.
        if (!e.Is("input.action") || e.Source != Jogador || e.Get("valor", 0.0) < 0.5)
        {
            return;
        }

        switch (e.Get("acao", string.Empty))
        {
            case "fabricar":
                ctx.Ui.Show("fabricacao");
                break;
            case "comer":
                Usar(ctx, "Não tenho nada para comer.", s_comidas);
                break;
            case "beber":
                Usar(ctx, "O cantil está vazio.", "agua");
                break;
            case "curar":
                Usar(ctx, "Não tenho bandagem.", "bandagem");
                break;
        }
    }

    private static void Usar(ScriptContext ctx, string semItem, params string[] itens)
    {
        var item = itens.FirstOrDefault(i => ctx.Items.Count(Jogador, i) > 0);
        if (item is null)
        {
            ctx.Game.Say(Jogador, semItem, durationS: 1.5f);
            return;
        }

        // A recusa mais comum é a condição do item (bandagem com a vida cheia).
        var uso = ctx.Items.Use(Jogador, item);
        if (!uso.Ok)
        {
            ctx.Log.Info($"'{item}' não foi usado: {uso.Error}");
        }
    }
}
