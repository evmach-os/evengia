using Proto = Evengia.Protocol.V1;

namespace Evengia.Sdk;

/// <summary>
/// Resposta de um comando de jogo. Uma recusa das regras (sem dinheiro, longe da bancada, item sem uso) não lança
/// exceção: vem com <see cref="Ok"/> falso e o motivo em <see cref="Error"/>. Se a recusa for um erro no seu script, use
/// <see cref="EnsureOk"/>.
/// </summary>
/// <param name="Command">Comando (<c>jogo.fabricar</c>...).</param>
/// <param name="Ok">Foi aceito.</param>
/// <param name="Error">Por que não foi (vazio se foi).</param>
/// <param name="Value">Valor devolvido (bool, long, double, string, Vec3, lista ou nulo).</param>
public sealed record CommandResult(string Command, bool Ok, string Error, object? Value)
{
    /// <summary>Lança se o comando foi recusado; senão devolve este mesmo resultado.</summary>
    /// <exception cref="EngineException">Recusado (<see cref="EngineErrorKind.FailedPrecondition"/>).</exception>
    public CommandResult EnsureOk() =>
        Ok ? this : throw new EngineException(EngineErrorKind.FailedPrecondition, $"comando \"{Command}\" recusado: {Error}");
}

/// <summary>Chamadas do serviço <c>Gameplay</c> usadas por várias APIs.</summary>
internal static class GameplayCalls
{
    public const string Service = "Gameplay";

    public static CommandResult Command(this EngineClient engine, string command, string source, string target, params (string Key, object? Value)[] data) =>
        engine.Command(Request(command, source, target, Pairs(data)));

    public static Task<CommandResult> CommandAsync(this EngineClient engine, CancellationToken ct, string command, string source, string target, params (string Key, object? Value)[] data) =>
        engine.CommandAsync(Request(command, source, target, Pairs(data)), ct);

    public static CommandResult Command(this EngineClient engine, Proto.CommandRequest request) =>
        ToResult(request, engine.Call(o => engine.GameplayRpc.Command(request, o), $"comando \"{request.Command}\"", Service));

    public static async Task<CommandResult> CommandAsync(this EngineClient engine, Proto.CommandRequest request, CancellationToken ct) =>
        ToResult(request, await engine.CallAsync(o => engine.GameplayRpc.CommandAsync(request, o), $"comando \"{request.Command}\"", ct, Service).ConfigureAwait(false));

    public static Proto.CommandRequest Request(string command, string source, string target, IEnumerable<KeyValuePair<string, object?>>? data)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(command);
        var request = new Proto.CommandRequest { Command = command, Source = source ?? string.Empty, Target = target ?? string.Empty };
        ProtoMap.Fill(request.Data, data);
        return request;
    }

    public static Proto.EntityRequest Entity(string entity)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(entity);
        return new Proto.EntityRequest { Id = entity };
    }

    private static IEnumerable<KeyValuePair<string, object?>> Pairs((string Key, object? Value)[] data) =>
        data.Select(d => KeyValuePair.Create(d.Key, d.Value));

    private static CommandResult ToResult(Proto.CommandRequest request, Proto.CommandReply reply) =>
        new(request.Command, reply.Ok, reply.Ok ? string.Empty : string.IsNullOrWhiteSpace(reply.Error) ? "sem motivo informado" : reply.Error, ProtoMap.FromProto(reply.Value));
}
