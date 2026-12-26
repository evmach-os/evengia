// Exemplo: quando o jogador entra no gatilho perto do NPC, o NPC acena (ação nomeada, a mesma que o jogador usa
// nos controles) e fala (evento "dialog.line", que a UI de jogo mostra como balão).
using Evengia.Sdk;

namespace Exemplos;

[Script("npc_sauda")]
public sealed class NpcSauda : GameScript
{
    private const string Npc = "npc1";
    private const string Jogador = "jogador";
    private const double Intervalo = 5.0;

    private double _ultimaSaudacao = double.NegativeInfinity;

    public override void OnEvent(ScriptContext ctx, GameEvent e)
    {
        if (!e.Is("trigger.enter") || !e.Involves(Jogador))
        {
            return;
        }

        // Não repete a saudação a cada passada pelo gatilho.
        if (e.Time - _ultimaSaudacao < Intervalo)
        {
            return;
        }

        _ultimaSaudacao = e.Time;
        ctx.Entities.Action(Npc, "acenar");
        ctx.Game.Say(Npc, "Olá, viajante! A chave da forja está logo ali.", listener: Jogador);
        ctx.Vars.Set("npc_saudou", true);

        // Para tocar um clipe de animação no corpo (vira alvo dos músculos): ctx.Entities.Animate(Npc, "acenar");
    }
}
