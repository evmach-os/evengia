// Move em círculo o que tem a etiqueta "em_volta": passarinho voando em volta da casa, gente passeando.
// A etiqueta "raio:3.0" diz o raio, m. A peça começa na borda direita do círculo.
using System.Globalization;
using Evengia.Sdk;

namespace Jogo;

[Script("em_volta")]
public sealed class EmVolta : GameScript
{
    private const float Velocidade = 1.4f;

    private readonly Dictionary<string, (Vec3 Centro, float Raio, Vec3 Escala)> _voltas = [];

    public override void OnTick(ScriptContext ctx, float dt)
    {
        // A lista muda pouco; a posição, a cada tick.
        if (ctx.Ticks % 120 == 0 || _voltas.Count == 0)
        {
            foreach (var e in ctx.Entities.List(tag: "em_volta"))
            {
                if (!_voltas.ContainsKey(e.Id))
                {
                    var raio = Raio(e);
                    _voltas[e.Id] = (e.Position - new Vec3(raio, 0f, 0f), raio, e.Transform.Scale);
                }
            }
        }

        foreach (var (id, (centro, raio, escala)) in _voltas)
        {
            var angulo = (float)(ctx.Time * Velocidade / raio % (2.0 * Math.PI));
            var ponto = centro + new Vec3(raio * MathF.Cos(angulo), 0f, raio * MathF.Sin(angulo));
            // De frente para onde vai: a tangente do círculo.
            var giro = Quat.FromAxisAngle(Vec3.Up, -angulo);
            ctx.Entities.Move(id, new Transform(ponto, giro, escala));
        }
    }

    private static float Raio(Entity e)
    {
        foreach (var t in e.Tags)
        {
            if (t.StartsWith("raio:", StringComparison.Ordinal)
                && float.TryParse(t.AsSpan(5), CultureInfo.InvariantCulture, out var r) && r > 0f)
            {
                return r;
            }
        }

        return 3f;
    }
}
