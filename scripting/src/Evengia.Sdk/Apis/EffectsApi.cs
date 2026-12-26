using System.Text.Json.Nodes;
using Proto = Evengia.Protocol.V1;

namespace Evengia.Sdk;

/// <summary>
/// Efeitos do jogo: roda qualquer <see cref="Effect"/> pelas mesmas regras da cena (ficam no replay), com atalhos para
/// partículas, explosões, calor e emissores.
/// </summary>
public sealed class EffectsApi
{
    private readonly EngineClient _engine;

    internal EffectsApi(EngineClient engine) => _engine = engine;

    /// <summary>Roda efeitos, na ordem, sem ator nem alvo.</summary>
    public void Run(params Effect[] effects) => Run(effects, string.Empty);

    /// <summary>Roda efeitos, na ordem.</summary>
    /// <param name="effects">Efeitos.</param>
    /// <param name="actor">Quem <see cref="Effect.Actor"/> representa.</param>
    /// <param name="target">Quem <see cref="Effect.Target"/> representa.</param>
    public void Run(IEnumerable<Effect> effects, string actor, string target = "") =>
        _engine.Call(o => _engine.GameplayRpc.RunEffects(Request(effects, actor, target), o), "rodar efeitos", GameplayCalls.Service);

    /// <summary>Versão assíncrona de <see cref="Run(IEnumerable{Effect}, string, string)"/>.</summary>
    public Task RunAsync(IEnumerable<Effect> effects, string actor = "", string target = "", CancellationToken ct = default) =>
        _engine.CallAsync(o => _engine.GameplayRpc.RunEffectsAsync(Request(effects, actor, target), o), "rodar efeitos", ct, GameplayCalls.Service);

    /// <summary>Liga ou desliga um emissor de efeito visual da cena.</summary>
    public void SetEmitter(string entity, bool on = true) => Run(Effect.SetEmitter(entity, on));

    /// <summary>Solta partículas de um material numa esfera (parâmetros em <see cref="Effect.EmitParticles"/>).</summary>
    public void EmitParticles(string material, Vec3 point, float radius, uint count, float size = 0.05f, Vec3 velocity = default, float? temperature = null) =>
        Run(Effect.EmitParticles(material, point, radius, count, size, velocity, temperature));

    /// <summary>Explode num ponto.</summary>
    public void Explode(Vec3 point, Explosion? explosion = null) => Run(Effect.ExplodeAt(point, explosion));

    /// <summary>Explode onde está uma entidade.</summary>
    public void Explode(string entity, Explosion? explosion = null) => Run(Effect.ExplodeOn(entity, explosion));

    /// <summary>Esquenta (ou esfria, com valor negativo) as partículas de uma região.</summary>
    public void Heat(string region, float degrees) => Run(Effect.Heat(region, degrees));

    private static Proto.EffectsRequest Request(IEnumerable<Effect> effects, string actor, string target)
    {
        ArgumentNullException.ThrowIfNull(effects);
        JsonArray array = Effect.ToArray(effects);
        if (array.Count == 0)
        {
            throw new ArgumentException("nenhum efeito para rodar", nameof(effects));
        }

        return new Proto.EffectsRequest { Json = array.ToJsonString(JsonValues.Compact), Actor = actor ?? string.Empty, Target = target ?? string.Empty };
    }
}
