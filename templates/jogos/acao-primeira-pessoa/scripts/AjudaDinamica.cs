// Dificuldade que cede: a partir da segunda volta ao checkpoint, o jogador renasce com um kit médico e mais munição.
// Para desligar, apague este arquivo; para outra curva, mude as constantes.
using Evengia.Sdk;

namespace PostoAvancado;

[Script("ajuda_dinamica")]
public sealed class AjudaDinamica : GameScript
{
    private const string Jogador = "jogador";
    private const int MortesParaAjudar = 2;
    private const int KitsNoMaximo = 3;
    private const int Balas = 30;

    public override void OnEvent(ScriptContext ctx, GameEvent e)
    {
        // "mortes" vem no evento porque não volta com o checkpoint.
        if (!e.Is("respawn") || e.Source != Jogador || e.Get("mortes", 0) < MortesParaAjudar)
        {
            return;
        }

        if (ctx.Items.Count(Jogador, "kit") < KitsNoMaximo)
        {
            ctx.Items.Give(Jogador, "kit");
        }

        if (ctx.Items.Count(Jogador, "rifle") > 0)
        {
            ctx.Items.Give(Jogador, "bala_rifle", Balas);
        }

        ctx.Log.Info($"ajuda depois de {e.Get("mortes", 0)} mortes");
    }
}
