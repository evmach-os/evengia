namespace Evengia.Sdk;

/// <summary>Nível de log (os mesmos nomes do contrato: trace, debug, info, warn, error).</summary>
public enum ScriptLogLevel
{
    /// <summary>Rastreamento detalhado.</summary>
    Trace = 0,

    /// <summary>Depuração.</summary>
    Debug = 1,

    /// <summary>Informação.</summary>
    Info = 2,

    /// <summary>Aviso.</summary>
    Warn = 3,

    /// <summary>Erro.</summary>
    Error = 4,
}

/// <summary>Destino local das linhas de log (o host escreve no console).</summary>
public interface IScriptLogSink
{
    /// <summary>Escreve uma linha.</summary>
    /// <param name="level">Nível.</param>
    /// <param name="source">Fonte (por exemplo <c>script:contador</c>).</param>
    /// <param name="message">Mensagem.</param>
    void Write(ScriptLogLevel level, string source, string message);
}

/// <summary>Sink que escreve no console (<c>HH:mm:ss.fff nível [fonte] mensagem</c>).</summary>
public sealed class ConsoleLogSink : IScriptLogSink
{
    private static readonly object s_lock = new();

    /// <summary>Instância compartilhada.</summary>
    public static ConsoleLogSink Instance { get; } = new();

    /// <summary>Nível mínimo escrito. Padrão <see cref="ScriptLogLevel.Info"/>.</summary>
    public ScriptLogLevel MinLevel { get; set; } = ScriptLogLevel.Info;

    /// <inheritdoc />
    public void Write(ScriptLogLevel level, string source, string message)
    {
        if (level < MinLevel)
        {
            return;
        }

        var line = $"{DateTime.Now:HH:mm:ss.fff} {ScriptLog.LevelName(level),-5} [{source}] {message}";
        lock (s_lock)
        {
            Console.Out.WriteLine(line);
        }
    }
}

/// <summary>
/// Log de um script: escreve no console do host e envia ao núcleo (<c>Engine.Log</c>, sem bloquear) as linhas de
/// nível <see cref="ScriptLogLevel.Info"/> para cima, que aparecem no editor e no MCP.
/// </summary>
public sealed class ScriptLog
{
    private readonly EngineClient? _engine;
    private readonly IScriptLogSink _sink;

    internal ScriptLog(EngineClient? engine, string source, IScriptLogSink sink)
    {
        _engine = engine;
        Source = source;
        _sink = sink;
    }

    /// <summary>Fonte das linhas (por exemplo <c>script:contador</c>).</summary>
    public string Source { get; }

    /// <summary>Escreve uma linha no nível dado.</summary>
    public void Write(ScriptLogLevel level, string message)
    {
        message ??= string.Empty;
        _sink.Write(level, Source, message);
        if (level >= ScriptLogLevel.Info)
        {
            _engine?.PostLog(level, Source, message);
        }
    }

    /// <summary>Rastreamento detalhado (só local).</summary>
    public void Trace(string message) => Write(ScriptLogLevel.Trace, message);

    /// <summary>Depuração (só local).</summary>
    public void Debug(string message) => Write(ScriptLogLevel.Debug, message);

    /// <summary>Informação.</summary>
    public void Info(string message) => Write(ScriptLogLevel.Info, message);

    /// <summary>Aviso.</summary>
    public void Warn(string message) => Write(ScriptLogLevel.Warn, message);

    /// <summary>Erro.</summary>
    public void Error(string message) => Write(ScriptLogLevel.Error, message);

    /// <summary>Erro com a exceção (tipo e mensagem).</summary>
    public void Error(Exception ex, string? message = null)
    {
        ArgumentNullException.ThrowIfNull(ex);
        Write(ScriptLogLevel.Error, string.IsNullOrEmpty(message) ? $"{ex.GetType().Name}: {ex.Message}" : $"{message}: {ex.GetType().Name}: {ex.Message}");
    }

    /// <summary>Nome do nível no contrato.</summary>
    public static string LevelName(ScriptLogLevel level) => level switch
    {
        ScriptLogLevel.Trace => "trace",
        ScriptLogLevel.Debug => "debug",
        ScriptLogLevel.Info => "info",
        ScriptLogLevel.Warn => "warn",
        _ => "error",
    };
}
