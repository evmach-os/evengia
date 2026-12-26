using System.Buffers;
using System.Collections.Concurrent;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;
using Grpc.Core;

namespace Evengia.Sdk;

/// <summary>Resposta de uma chamada; a memória é da engine até <see cref="NativeEngine.Free"/>.</summary>
[StructLayout(LayoutKind.Sequential)]
internal unsafe struct NativeReply
{
    public byte* Data;
    public nint Length;
    public nint Capacity;
}

/// <summary>Funções da engine para os scripts no mesmo processo (<c>crates/scripts/src/csharp.rs</c>).</summary>
[StructLayout(LayoutKind.Sequential)]
internal unsafe struct NativeEngine
{
    public nint Context;

    /// <summary>Número da função pelo nome (<c>Entities.Get</c>), ou -1.</summary>
    public delegate* unmanaged<byte*, int, int> Method;

    /// <summary>Chama: contexto, função, pedido, tamanho, prazo em ms, resposta. Devolve o código do gRPC.</summary>
    public delegate* unmanaged<nint, int, byte*, int, int, NativeReply*, int> Call;

    /// <summary>Solta uma resposta.</summary>
    public delegate* unmanaged<NativeReply*, void> Free;

    /// <summary>Pede um ponto fixo, mesmo com o jogo parado.</summary>
    public delegate* unmanaged<nint, void> Wake;

    /// <summary>Primeira parte de uma chamada, a que precisa da engine: contexto, função, pedido, tamanho, prazo em ms.</summary>
    public delegate* unmanaged<nint, int, byte*, int, int, nint> Begin;

    /// <summary>O resto da chamada (disco), em qualquer thread, uma vez. Devolve o código do gRPC.</summary>
    public delegate* unmanaged<nint, NativeReply*, int> Finish;
}

/// <summary>
/// Transporte dentro do processo: as mesmas chamadas geradas do proto, sem rede. No ponto fixo do passo
/// (<see cref="AtFixedPoint"/>) a engine já está em mãos e até as versões assíncronas respondem na hora, menos a que
/// salva o jogo: a cópia do mundo é feita na hora e o disco fica para outra thread.
/// </summary>
internal sealed unsafe class InProcessInvoker(NativeEngine engine) : CallInvoker
{
    /// <summary>Espera o quadro da janela: a versão assíncrona nunca segura o passo.</summary>
    private const string SlowMethod = "/evengia.v1.Media/Screenshot";

    private const string SaveMethod = "/evengia.v1.Snapshots/Save";

    private const string Package = "/evengia.v1.";

    [ThreadStatic]
    private static bool t_fixedPoint;

    [ThreadStatic]
    private static Writer? t_writer;

    private readonly ConcurrentDictionary<IMethod, int> _methods = new(ReferenceEqualityComparer.Instance);

    /// <summary>Esta thread está no ponto fixo do passo.</summary>
    public static bool AtFixedPoint
    {
        get => t_fixedPoint;
        set => t_fixedPoint = value;
    }

    public void Wake() => engine.Wake(engine.Context);

    public override TResponse BlockingUnaryCall<TRequest, TResponse>(Method<TRequest, TResponse> method, string? host, CallOptions options, TRequest request)
    {
        var started = Stopwatch.GetTimestamp();
        try
        {
            return Invoke(method, options, request);
        }
        finally
        {
            ScriptGuard.AddEngineTime(Stopwatch.GetTimestamp() - started);
        }
    }

    public override AsyncUnaryCall<TResponse> AsyncUnaryCall<TRequest, TResponse>(Method<TRequest, TResponse> method, string? host, CallOptions options, TRequest request)
    {
        Task<TResponse> response;
        if (t_fixedPoint && method.FullName == SaveMethod)
        {
            response = Save(method, options, request);
        }
        else if (t_fixedPoint && method.FullName != SlowMethod)
        {
            try
            {
                response = Task.FromResult(BlockingUnaryCall(method, host, options, request));
            }
            catch (RpcException ex)
            {
                response = Task.FromException<TResponse>(ex);
            }
        }
        else
        {
            response = Task.Run(() => Invoke(method, options, request), options.CancellationToken);
        }

        return new AsyncUnaryCall<TResponse>(
            response,
            Task.FromResult(new Metadata()),
            () => response.Exception?.InnerException is RpcException ex ? ex.Status : Status.DefaultSuccess,
            () => [],
            () => { });
    }

    public override AsyncServerStreamingCall<TResponse> AsyncServerStreamingCall<TRequest, TResponse>(Method<TRequest, TResponse> method, string? host, CallOptions options, TRequest request) =>
        throw NoStreams();

    public override AsyncClientStreamingCall<TRequest, TResponse> AsyncClientStreamingCall<TRequest, TResponse>(Method<TRequest, TResponse> method, string? host, CallOptions options) =>
        throw NoStreams();

    public override AsyncDuplexStreamingCall<TRequest, TResponse> AsyncDuplexStreamingCall<TRequest, TResponse>(Method<TRequest, TResponse> method, string? host, CallOptions options) =>
        throw NoStreams();

    private static RpcException NoStreams() =>
        new(new Status(StatusCode.Unimplemented, "dentro do processo não há fluxos: os eventos chegam por OnEvent"));

    private Task<TResponse> Save<TRequest, TResponse>(Method<TRequest, TResponse> method, CallOptions options, TRequest request)
        where TRequest : class
        where TResponse : class
    {
        var started = Stopwatch.GetTimestamp();
        try
        {
            var (number, timeout, writer) = Prepare(method, options, request);
            nint pending;
            fixed (byte* data = writer.Written)
            {
                pending = engine.Begin(engine.Context, number, data, writer.Written.Length, timeout);
            }

            // sem o cancelamento: o que começou precisa terminar
            return Task.Run(() =>
            {
                NativeReply reply = default;
                return Read(method, engine.Finish(pending, &reply), &reply);
            });
        }
        catch (RpcException ex)
        {
            return Task.FromException<TResponse>(ex);
        }
        finally
        {
            ScriptGuard.AddEngineTime(Stopwatch.GetTimestamp() - started);
        }
    }

    private TResponse Invoke<TRequest, TResponse>(Method<TRequest, TResponse> method, CallOptions options, TRequest request)
        where TRequest : class
        where TResponse : class
    {
        var (number, timeout, writer) = Prepare(method, options, request);
        NativeReply reply = default;
        int code;
        fixed (byte* data = writer.Written)
        {
            code = engine.Call(engine.Context, number, data, writer.Written.Length, timeout, &reply);
        }

        return Read(method, code, &reply);
    }

    private (int Number, int Timeout, Writer Writer) Prepare<TRequest, TResponse>(Method<TRequest, TResponse> method, CallOptions options, TRequest request)
        where TRequest : class
        where TResponse : class
    {
        var number = _methods.GetOrAdd(method, Resolve);
        if (number < 0)
        {
            throw new RpcException(new Status(StatusCode.Unimplemented, $"{method.FullName} não está na tabela da engine"));
        }

        var writer = t_writer ??= new Writer();
        writer.Reset();
        method.RequestMarshaller.ContextualSerializer(request, writer);
        var timeout = options.Deadline is { } deadline
            ? (int)Math.Clamp((deadline - DateTime.UtcNow).TotalMilliseconds, 1, int.MaxValue)
            : int.MaxValue;
        return (number, timeout, writer);
    }

    /// <summary>Lê a resposta e a solta.</summary>
    private TResponse Read<TRequest, TResponse>(Method<TRequest, TResponse> method, int code, NativeReply* reply)
        where TRequest : class
        where TResponse : class
    {
        try
        {
            var bytes = new ReadOnlySpan<byte>(reply->Data, (int)reply->Length);
            if (code != 0)
            {
                throw new RpcException(new Status((StatusCode)code, Encoding.UTF8.GetString(bytes)));
            }

            return method.ResponseMarshaller.ContextualDeserializer(new Reader(bytes.ToArray()));
        }
        finally
        {
            engine.Free(reply);
        }
    }

    private int Resolve(IMethod method)
    {
        // "/evengia.v1.Entities/Get" → "Entities.Get"
        if (!method.FullName.StartsWith(Package, StringComparison.Ordinal))
        {
            return -1;
        }

        var name = Encoding.UTF8.GetBytes(method.FullName[Package.Length..].Replace('/', '.'));
        fixed (byte* data = name)
        {
            return engine.Method(data, name.Length);
        }
    }

    private sealed class Writer : SerializationContext
    {
        private readonly ArrayBufferWriter<byte> _buffer = new(256);

        public ReadOnlySpan<byte> Written => _buffer.WrittenSpan;

        public void Reset() => _buffer.ResetWrittenCount();

        public override void SetPayloadLength(int payloadLength)
        {
        }

        public override IBufferWriter<byte> GetBufferWriter() => _buffer;

        public override void Complete(byte[] payload) => _buffer.Write(payload);

        public override void Complete()
        {
        }
    }

    private sealed class Reader(byte[] data) : DeserializationContext
    {
        public override int PayloadLength => data.Length;

        public override byte[] PayloadAsNewBuffer() => data;

        public override ReadOnlySequence<byte> PayloadAsReadOnlySequence() => new(data);
    }
}
