// A Nina segue a Lia depois de resgatada, e corre até ela quando a ação extra da fase "chamar"
// (tecla Q / botão RB) é apertada.
//
// Por que é script e não regra: as regras da cena reagem a condições e eventos com efeitos
// pontuais (mover para um ponto, falar, dar item...). Seguir alguém é um comportamento contínuo
// (a cada tick, um passo na direção de um alvo que se move), e reagir a uma ação específica do
// controle precisa ler o nome da ação nos dados do evento "input.action" — nenhuma das duas
// coisas cabe na linguagem de condições. A fase continua vencível sem o script (a cinemática
// final leva a Nina para o barco); com ele, ela acompanha a jogadora pelo caminho.
using Evengia.Sdk;

namespace EnseadaDoFarol;

[Script("nina_segue")]
public sealed class NinaSegue : GameScript
{
    private const string Nina = "nina";
    private const string Jogadora = "jogador";

    /// <summary>Distância que a Nina mantém da jogadora, m.</summary>
    private const float Folga = 1.2f;

    /// <summary>Multiplicador da velocidade dela: normal e quando chamada.</summary>
    private const float Passo = 0.95f;
    private const float PassoChamada = 1.7f;

    private bool _seguindo;
    private double _chamadaAte;
    private float _eixo;

    public override void OnStart(ScriptContext ctx)
    {
        // Depois de uma recarga a quente o script recomeça do zero: retoma do estado do jogo.
        _seguindo = ctx.Vars.Get("nina_salva", false);
        ctx.Log.Info(_seguindo ? "a Nina já está seguindo a Lia" : "esperando o resgate da Nina");
    }

    public override void OnTick(ScriptContext ctx, float dt)
    {
        if (!_seguindo)
        {
            // Não precisa olhar a cada tick: 6 vezes por segundo basta.
            if (ctx.Ticks % 10 != 0 || !ctx.Vars.Get("nina_salva", false))
            {
                return;
            }

            _seguindo = true;
            ctx.Game.Say(Nina, "Estou logo atrás de você!", listener: Jogadora, durationS: 1.5f);
        }

        var nina = ctx.Entities.Find(Nina);
        var lia = ctx.Entities.Find(Jogadora);
        if (nina is null || lia is null || !lia.Alive)
        {
            return;
        }

        // Ela é um personagem com gravidade e animação: recebe a ação de andar, como a jogadora, e a
        // física cuida do chão. Perto o bastante, para.
        var falta = lia.Position.X - nina.Position.X;
        var velocidade = ctx.Time < _chamadaAte ? PassoChamada : Passo;
        var eixo = MathF.Abs(falta) <= Folga ? 0f : MathF.Sign(falta) * velocidade;
        if (MathF.Abs(eixo - _eixo) < 0.01f)
        {
            return;
        }

        _eixo = eixo;
        ctx.Entities.Action(Nina, "mover", new Dictionary<string, object?>
        {
            ["direcao"] = new Vec3(eixo, 0f, 0f),
        });
    }

    public override void OnEvent(ScriptContext ctx, GameEvent e)
    {
        // A ação extra da fase chega como "input.action" com o nome da ação nos dados.
        if (!e.Is("input.action") || e.Source != Jogadora || e.Get("acao", string.Empty) != "chamar")
        {
            return;
        }

        if (e.Get("valor", 0.0) < 0.5)
        {
            return;
        }

        if (!_seguindo)
        {
            ctx.Game.Say(Jogadora, "Nina! Aguente firme, estou chegando!", durationS: 1.5f);
            return;
        }

        _chamadaAte = e.Time + 2.0;
        ctx.Game.Say(Nina, "Já vou!", listener: Jogadora, durationS: 0.8f);
    }
}
