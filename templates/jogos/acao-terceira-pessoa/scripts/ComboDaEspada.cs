// Combo: o terceiro golpe de espada certeiro seguido fere mais o alvo. A conta fica na variável `combo` (0 a 2), que o
// HUD pode mostrar. A fase é vencível sem este script; ele só recompensa quem não para de bater.
using Evengia.Sdk;

namespace MedalhaoDoVale;

[Script("combo_da_espada")]
public sealed class ComboDaEspada : GameScript
{
    private const string Jogador = "jogador";
    private const string Arma = "espada";
    private const int Golpes = 3;
    private const double JanelaS = 1.3;
    private const float DanoExtra = 15f;

    private int _seguidos;
    private double _ultimo;

    public override void OnStart(ScriptContext ctx) => Contar(ctx, 0);

    public override void OnEvent(ScriptContext ctx, GameEvent e)
    {
        // Só golpes da arma contam: o dano extra abaixo também gera "combat.hit", mas sem arma.
        if (!e.Is("combat.hit") || e.Source != Jogador || e.Get("arma", string.Empty) != Arma)
        {
            return;
        }

        var seguidos = e.Time - _ultimo <= JanelaS ? _seguidos + 1 : 1;
        _ultimo = e.Time;
        if (seguidos < Golpes)
        {
            Contar(ctx, seguidos);
            return;
        }

        Contar(ctx, 0);
        ctx.Weapons.Hurt(e.Target, DanoExtra, author: Jogador, type: "corte");
        ctx.Audio.PlayOn("golpe_chefe", e.Target, volume: 0.8f, pitch: 1.3f);
    }

    public override void OnTick(ScriptContext ctx, float dt)
    {
        if (_seguidos > 0 && ctx.Time - _ultimo > JanelaS)
        {
            Contar(ctx, 0);
        }
    }

    private void Contar(ScriptContext ctx, int seguidos)
    {
        if (seguidos != _seguidos)
        {
            _seguidos = seguidos;
            ctx.Vars.Set("combo", seguidos);
        }
    }
}
