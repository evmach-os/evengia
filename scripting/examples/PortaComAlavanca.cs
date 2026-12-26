// Exemplo: apertar "interagir" perto da alavanca abre ou fecha o portão, com som. O portão sobe devagar pelo efeito
// Deslizar; a variável "portao_aberto" guarda o estado (sobrevive à recarga do script e ao jogo salvo).
using Evengia.Sdk;

namespace Exemplos;

[Script("porta_com_alavanca")]
public sealed class PortaComAlavanca : GameScript
{
    private const string Alavanca = "alavanca1";
    private const string Portao = "portao1";
    private const string Jogador = "jogador";
    private const string Aberto = "portao_aberto";
    private const float Alcance = 2f;
    private const float Altura = 3f;

    public override void OnTick(ScriptContext ctx, float dt)
    {
        // Precisa olhar em todo tick: "pressionada" só vale no tick em que aconteceu.
        if (!ctx.Input.ActionPressed("interagir")
            || ctx.Entities.Find(Jogador) is not { } jogador
            || ctx.Entities.Find(Alavanca) is not { } alavanca
            || Vec3.Distance(jogador.Position, alavanca.Position) > Alcance)
        {
            return;
        }

        var abrir = !ctx.Vars.Get(Aberto, false);
        var portao = ctx.Entities.Get(Portao).Position;
        ctx.Vars.Set(Aberto, abrir);
        ctx.Audio.PlayOn("alavanca", Alavanca);
        ctx.Effects.Run(Effect.Slide(Portao, portao with { Y = abrir ? Altura : 0f }, seconds: 1.5f));
        ctx.Log.Info(abrir ? "abrindo o portão" : "fechando o portão");
    }
}
