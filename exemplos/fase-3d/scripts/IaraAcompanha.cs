// A Iara acompanha o Bento depois da conversa e atende ao assobio (ação extra da fase "assobiar",
// tecla Q / botão RB).
//
// Por que é script e não regra: andar até alguém pelo caminho calculado pela navegação é a ação
// nomeada "andar_ate" com parâmetros (alvo, seguir, distância) — os efeitos da cena mandam ações
// só com um valor numérico. E reagir a uma ação específica do controle precisa ler o nome da
// ação nos dados do evento "input.action", o que a linguagem de condições não faz. A fase é
// vencível sem o script; com ele a Iara vai junto pelo vale.
using Evengia.Sdk;

namespace ValeDaNascente;

[Script("iara_acompanha")]
public sealed class IaraAcompanha : GameScript
{
    private const string Iara = "iara";
    private const string Bento = "bento";

    private bool _acompanhando;

    public override void OnStart(ScriptContext ctx)
    {
        // Depois de uma recarga a quente o script recomeça do zero: retoma do estado do jogo.
        _acompanhando = false;
        if (ctx.Vars.Get("falou_iara", false))
        {
            Seguir(ctx, distancia: 2.5f);
        }
    }

    public override void OnEvent(ScriptContext ctx, GameEvent e)
    {
        // Fim da conversa: o diálogo termina com o efeito Evento(tipo: "conversa.iara").
        if (e.Is("conversa.iara") && !_acompanhando)
        {
            ctx.Game.Say(Iara, "Vou logo atrás de você.", listener: Bento, durationS: 1.6f);
            Seguir(ctx, distancia: 2.5f);
            return;
        }

        // A Iara vai junto até o fim, e o assobio a traz para perto na hora.
        if (e.Is("input.action") && e.Source == Bento && e.Get("acao", string.Empty) == "assobiar" && e.Get("valor", 0.0) >= 0.5)
        {
            ctx.Game.Say(Bento, "Iara, aqui!", durationS: 1.0f);
            Seguir(ctx, distancia: 1.5f);
            return;
        }

        // Ao renascer (o mundo volta ao checkpoint), o pedido de seguir pode ter ficado para trás.
        if (e.Is("respawn") && _acompanhando)
        {
            Seguir(ctx, distancia: 2.5f);
        }
    }

    private void Seguir(ScriptContext ctx, float distancia)
    {
        // Ação nomeada da navegação: calcula o caminho pelo terreno (evitando água funda) e a
        // marcha do corpo da Iara anda por ele, acompanhando o Bento.
        ctx.Entities.Action(
            Iara,
            "andar_ate",
            new Dictionary<string, object?>
            {
                ["alvo"] = Bento,
                ["seguir"] = true,
                ["distancia"] = distancia,
                ["max_distancia"] = distancia + 2.0,
                ["perfil"] = "humano",
            });
        _acompanhando = true;
    }
}
