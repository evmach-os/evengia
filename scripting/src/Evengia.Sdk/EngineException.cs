using Grpc.Core;

namespace Evengia.Sdk;

/// <summary>Categoria de uma falha devolvida pelo núcleo (espelha os status gRPC do contrato).</summary>
public enum EngineErrorKind
{
    /// <summary>Outro erro.</summary>
    Other = 0,

    /// <summary>Argumento inválido (INVALID_ARGUMENT): JSON de operação errado, expressão inválida etc.</summary>
    InvalidArgument,

    /// <summary>Não encontrado (NOT_FOUND): entidade, câmera, variável, snapshot.</summary>
    NotFound,

    /// <summary>Estado não permite (FAILED_PRECONDITION): por exemplo, entidade sem corpo.</summary>
    FailedPrecondition,

    /// <summary>Sem permissão (PERMISSION_DENIED).</summary>
    PermissionDenied,

    /// <summary>Núcleo fora do ar ou conexão caída (UNAVAILABLE).</summary>
    Unavailable,

    /// <summary>Passou do prazo (DEADLINE_EXCEEDED): a chamada síncrona demorou mais que o limite.</summary>
    Timeout,

    /// <summary>O núcleo não implementa essa chamada (UNIMPLEMENTED).</summary>
    Unimplemented,

    /// <summary>Chamada cancelada.</summary>
    Cancelled,
}

/// <summary>Falha numa chamada ao núcleo da Evengia. A mensagem diz o que se tentou fazer e o que o núcleo respondeu.</summary>
public sealed class EngineException : Exception
{
    /// <summary>Cria a exceção.</summary>
    /// <param name="kind">Categoria.</param>
    /// <param name="message">Mensagem.</param>
    /// <param name="inner">Causa.</param>
    public EngineException(EngineErrorKind kind, string message, Exception? inner = null)
        : base(message, inner)
    {
        Kind = kind;
    }

    /// <summary>Categoria da falha.</summary>
    public EngineErrorKind Kind { get; }

    /// <summary>
    /// Serviço que falta na engine conectada (por exemplo <c>evengia.v1.Physics</c>), quando ela é mais antiga que este
    /// SDK; nulo nas outras falhas.
    /// </summary>
    public string? MissingService { get; private init; }

    /// <summary>Atalho: <see cref="Kind"/> é <see cref="EngineErrorKind.NotFound"/>.</summary>
    public bool IsNotFound => Kind == EngineErrorKind.NotFound;

    /// <summary>Atalho: o núcleo está fora do ar (<see cref="EngineErrorKind.Unavailable"/>).</summary>
    public bool IsUnavailable => Kind == EngineErrorKind.Unavailable;

    /// <summary>
    /// Falha de conexão, não do pedido: núcleo fora do ar, sem resposta no prazo ou chamada cancelada. Tentar de novo
    /// mais tarde pode dar certo (no Windows, uma conexão recusada costuma aparecer como prazo esgotado).
    /// </summary>
    public bool IsTransient => Kind is EngineErrorKind.Unavailable or EngineErrorKind.Timeout or EngineErrorKind.Cancelled;

    internal static EngineException From(RpcException ex, string operation, string? service = null)
    {
        var kind = ex.StatusCode switch
        {
            StatusCode.InvalidArgument => EngineErrorKind.InvalidArgument,
            StatusCode.NotFound => EngineErrorKind.NotFound,
            StatusCode.FailedPrecondition => EngineErrorKind.FailedPrecondition,
            StatusCode.PermissionDenied or StatusCode.Unauthenticated => EngineErrorKind.PermissionDenied,
            StatusCode.Unavailable => EngineErrorKind.Unavailable,
            StatusCode.DeadlineExceeded => EngineErrorKind.Timeout,
            StatusCode.Unimplemented => EngineErrorKind.Unimplemented,
            StatusCode.Cancelled => EngineErrorKind.Cancelled,
            _ => EngineErrorKind.Other,
        };
        if (kind == EngineErrorKind.Unimplemented && service is not null)
        {
            var reason = string.IsNullOrWhiteSpace(ex.Status.Detail) ? string.Empty : $" (resposta: {ex.Status.Detail})";
            return new EngineException(
                kind,
                $"{operation}: a engine conectada não oferece o serviço evengia.v1.{service}, ou esta chamada dele; ela é mais antiga que este SDK, atualize a engine{reason}",
                ex)
            {
                MissingService = $"evengia.v1.{service}",
            };
        }

        var what = kind switch
        {
            EngineErrorKind.InvalidArgument => "argumento inválido",
            EngineErrorKind.NotFound => "não encontrado",
            EngineErrorKind.FailedPrecondition => "não permitido no estado atual",
            EngineErrorKind.PermissionDenied => "sem permissão",
            EngineErrorKind.Unavailable => "núcleo indisponível",
            EngineErrorKind.Timeout => "o núcleo não respondeu a tempo",
            EngineErrorKind.Unimplemented => "o núcleo não implementa esta chamada",
            EngineErrorKind.Cancelled => "cancelado",
            _ => $"erro {ex.StatusCode}",
        };
        // Em falhas de transporte o detalhe vem do próprio cliente gRPC (em inglês, sem nada útil para o script);
        // nas demais vem do núcleo e explica o que houve.
        var transport = kind is EngineErrorKind.Unavailable or EngineErrorKind.Timeout or EngineErrorKind.Cancelled;
        var detail = transport || string.IsNullOrWhiteSpace(ex.Status.Detail) ? string.Empty : $": {ex.Status.Detail}";
        return new EngineException(kind, $"{operation}: {what}{detail}", ex);
    }
}
