// O que o HUD não tira direto da corrida: velocímetro e aviso de carro preso. Também troca a câmera e
// devolve o acelerador a quem largou com ele apertado.
//
// Por que é script e não regra: precisa ler a velocidade, medir tempo parado e reagir a uma ação do
// controle. As telas leem as variáveis (ui/hud.ui.ron: var.velocidade_kmh e var.aviso_pista).
using Evengia.Sdk;

namespace VoltaRapida;

[Script("painel_do_carro")]
public sealed class PainelDoCarro : GameScript
{
    private const string Jogador = "jogador";
    private const string Aviso = "Preso? R ou Y volta à pista. F ou X desvira o carro.";
    private const float ParadoMps = 1f;
    private const float EsperaAvisoS = 3f;

    // Só quem já andou pode estar preso: parado na largada não conta.
    private const float AndouMps = 4f;

    private static readonly string[] s_cameras = ["cam_perseguicao", "cam_perto"];

    // Os ids das corridas das cenas.
    private static readonly string[] s_corridas = ["gp_lago", "gp_barranco"];

    // Os eixos que a contagem regressiva zera a cada passo.
    private static readonly string[] s_eixos = ["acelerar", "virar"];

    private int _camera;
    private long _kmh = -1;
    private float _paradoS;
    private bool _avisando;
    private bool _correndo;
    private bool _andou;

    public override void OnStart(ScriptContext ctx)
    {
        Recomecar();

        // Depois de uma recarga a quente (ou de um jogo carregado) a corrida pode já ter largado.
        _correndo = s_corridas.Any(c => ctx.Race.Find(c) is { TimeS: > 0 });
    }

    public override void OnTick(ScriptContext ctx, float dt)
    {
        if (ctx.Input.ActionPressed("trocar_camera"))
        {
            _camera = (_camera + 1) % s_cameras.Length;
            ctx.Cameras.Activate(s_cameras[_camera], 0.3f);
        }

        _paradoS += dt;
        if (ctx.Ticks % 6 != 0 || ctx.Entities.Find(Jogador) is null)
        {
            return;
        }

        var velocidade = ctx.Physics.Velocity(Jogador).Length;
        var kmh = (long)MathF.Round(velocidade * 3.6f);
        if (kmh != _kmh)
        {
            _kmh = kmh;
            ctx.Vars.Set("velocidade_kmh", kmh);
        }

        _andou |= _correndo && velocidade > AndouMps;
        var acelerando = MathF.Abs(ctx.Input.Action("acelerar").Value) > 0.2f;
        if (!_andou || !acelerando || !_correndo || velocidade > ParadoMps)
        {
            _paradoS = 0f;
        }

        var avisar = _paradoS > EsperaAvisoS;
        if (avisar != _avisando)
        {
            _avisando = avisar;
            ctx.Vars.Set("aviso_pista", avisar ? Aviso : string.Empty);
        }
    }

    public override void OnEvent(ScriptContext ctx, GameEvent e)
    {
        if (e.Is("race.countdown"))
        {
            // O script continua o mesmo entre uma cena e outra: cada contagem é uma corrida nova.
            Recomecar();
        }
        else if (e.Is("race.start"))
        {
            _correndo = true;
            _paradoS = 0f;

            // Durante a contagem a corrida segura os carros e zera os comandos; o jogo só manda uma ação de novo
            // quando ela muda. Sem isto, quem já estava com o acelerador no fundo ficaria parado na largada.
            foreach (var eixo in s_eixos)
            {
                var valor = ctx.Input.Action(eixo).Value;
                if (valor != 0f)
                {
                    ctx.Entities.Action(Jogador, eixo, valor);
                }
            }
        }
        else if (e.Is("game.won") || e.Is("game.lost") || (e.Is("race.finish") && e.Source == Jogador))
        {
            _correndo = false;
        }
    }

    private void Recomecar()
    {
        _camera = 0;
        _kmh = -1;
        _paradoS = 0f;
        _avisando = false;
        _correndo = false;
        _andou = false;
    }
}
