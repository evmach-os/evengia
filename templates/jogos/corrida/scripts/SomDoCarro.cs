// O tom do motor acompanha a velocidade e as batidas fazem barulho.
//
// Por que é script e não regra: a cena liga os motores (regra "ligar_motores"), mas mudar o tom com a
// velocidade e medir a força da batida pede conta. Sem o script a corrida funciona igual, com o motor
// num tom só. Para um carro novo, acrescente-o em s_motores.
using Evengia.Sdk;

namespace VoltaRapida;

[Script("som_do_carro")]
public sealed class SomDoCarro : GameScript
{
    // Carro e som do motor dele (os ids de `sons` na cena).
    private static readonly (string Carro, string Som)[] s_motores =
    [
        ("jogador", "motor"),
        ("rival_vermelho", "motor_rival"),
        ("rival_verde", "motor_rival"),
        ("rival_amarelo", "motor_rival"),
    ];

    private const float VelocidadeMaxima = 28f; // a mesma de ferramentas/pistas.py
    private const double BatidaMinima = 2.5; // m/s; abaixo disso é só raspão
    private const double IntervaloBatidaS = 0.25;

    private readonly Dictionary<string, float> _tons = [];
    private double _ultimaBatida = double.NegativeInfinity;
    private bool _acabou;

    public override void OnStart(ScriptContext ctx) => Recomecar();

    public override void OnTick(ScriptContext ctx, float dt)
    {
        // Um carro por vez, a cada 2 ticks: cada um se atualiza umas 7 vezes por segundo.
        if (_acabou || ctx.Ticks % 2 != 0)
        {
            return;
        }

        var (carro, som) = s_motores[ctx.Ticks / 2 % s_motores.Length];
        if (ctx.Entities.Find(carro) is null)
        {
            return;
        }

        var rapidez = Math.Clamp(ctx.Physics.Velocity(carro).Length / VelocidadeMaxima, 0f, 1.2f);

        // Três marchas: o tom sobe dentro da marcha e cai na troca.
        var marcha = Math.Min((int)(rapidez * 3f), 2);
        var tom = 0.75f + (0.2f * marcha) + (0.7f * ((rapidez * 3f) - marcha));

        // Tocar de novo um som em laço troca o tom dele; só vale o pedido quando dá para ouvir a diferença.
        if (MathF.Abs(tom - _tons.GetValueOrDefault(carro)) < 0.04f)
        {
            return;
        }

        _tons[carro] = tom;
        ctx.Audio.PlayOn(som, carro, 0.7f + (0.3f * rapidez), tom);
    }

    public override void OnEvent(ScriptContext ctx, GameEvent e)
    {
        if (e.Is("game.won") || e.Is("game.lost"))
        {
            _acabou = true;
            return;
        }

        // O script continua o mesmo entre uma cena e outra: cada contagem é uma corrida nova.
        if (e.Is("race.countdown"))
        {
            Recomecar();
            return;
        }

        if (!e.Is("contato.inicio") || !e.Involves("jogador"))
        {
            return;
        }

        var forca = e.Get("velocidade", 0.0);
        if (forca < BatidaMinima || ctx.Time - _ultimaBatida < IntervaloBatidaS)
        {
            return;
        }

        _ultimaBatida = ctx.Time;
        ctx.Audio.PlayOn("acerto", "jogador", (float)Math.Clamp(forca / 10.0, 0.3, 1.0));
    }

    private void Recomecar()
    {
        _tons.Clear();
        _ultimaBatida = double.NegativeInfinity;
        _acabou = false;
    }
}
