// Teclas diretas do jogador: H usa um kit médico, 1 a 4 trocam de arma.
//
// Por que é script: as regras da cena reagem a eventos, mas não leem os dados deles, e o nome da ação vem nos dados
// de "input.action". As ações estão em controles.ron; para outra arma, acrescente a ação lá e uma linha em Armas.
using Evengia.Sdk;

namespace PostoAvancado;

[Script("atalhos")]
public sealed class Atalhos : GameScript
{
    private const string Jogador = "jogador";

    private static readonly Dictionary<string, string> Armas = new()
    {
        ["arma_1"] = "pistola",
        ["arma_2"] = "rifle",
        ["arma_3"] = "escopeta",
        ["arma_4"] = "granada",
    };

    public override void OnEvent(ScriptContext ctx, GameEvent e)
    {
        // valor >= 0,5 = apertou; o mesmo evento sai de novo, com zero, ao soltar.
        if (!e.Is("input.action") || e.Source != Jogador || e.Get("valor", 0.0) < 0.5)
        {
            return;
        }

        var acao = e.Get("acao", string.Empty);
        if (acao == "curar")
        {
            // O resultado diz se deu; a condição de uso (vida abaixo de 100) está em `usos`, na cena.
            Recusar(ctx, ctx.Items.Use(Jogador, "kit"));
        }
        else if (Armas.TryGetValue(acao, out var arma))
        {
            Recusar(ctx, ctx.Weapons.Equip(Jogador, arma));
        }
    }

    private static void Recusar(ScriptContext ctx, CommandResult r)
    {
        if (!r.Ok)
        {
            ctx.Audio.Play("vazia", volume: 0.5f);
            ctx.Log.Info($"atalho recusado: {r.Error}");
        }
    }
}
