// Exemplo: abre a porta quando o jogador tem pelo menos uma chave (variável de jogo "chaves").
//
// A mesma regra caberia na cena, sem código:
//     SceneOp.AddRule("abre_porta", "var(\"chaves\") >= 1", [SceneOp.SetProp("porta1", "aberta", true)])
// O script entra quando a regra não dá conta: aqui ele também grava uma variável, avisa os outros scripts com um
// evento e lembra do estado depois de uma recarga a quente.
using Evengia.Sdk;

namespace Exemplos;

[Script("porta_com_chave")]
public sealed class PortaComChave : GameScript
{
    private const string Porta = "porta1";

    private bool _aberta;

    public override void OnStart(ScriptContext ctx)
    {
        // Depois de salvar o arquivo o script recomeça do zero: retoma do estado do jogo.
        _aberta = ctx.Entities.Find(Porta)?.Prop("aberta", false) ?? false;
        ctx.Log.Info(_aberta ? "a porta já está aberta" : "esperando a chave para abrir a porta");
    }

    public override void OnTick(ScriptContext ctx, float dt)
    {
        // Não precisa olhar a cada passo: 6 vezes por segundo basta (60 ticks/s).
        if (_aberta || ctx.Ticks % 10 != 0)
        {
            return;
        }

        var chaves = ctx.Vars.Get("chaves", 0);
        if (chaves < 1)
        {
            return;
        }

        _aberta = true;
        ctx.Scene.Apply(SceneOp.SetProp(Porta, "aberta", true));
        ctx.Vars.Set("porta_aberta", true);
        ctx.Game.Fire("porta.aberta", source: Porta, target: "jogador", data: new Dictionary<string, object?> { ["chaves"] = chaves });
        ctx.Log.Info($"porta aberta com {chaves} chave(s)");
    }

    public override void OnEvent(ScriptContext ctx, GameEvent e)
    {
        if (e.Is("item.coletado") && e.Get("item", string.Empty) == "chave")
        {
            ctx.Log.Info($"{e.Source} pegou uma chave");
        }
    }
}
