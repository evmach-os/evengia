using Evengia.Sdk;

namespace Evengia.ScriptHost;

/// <summary>
/// Log do host: escreve no console (<c>HH:mm:ss.fff nível [fonte] mensagem</c>) e, se houver um núcleo, envia as
/// linhas de informação para cima também a ele (fonte <c>scripthost</c>), para que o editor e o MCP vejam recargas e
/// erros de script. Também é o destino local do log dos scripts.
/// </summary>
internal sealed class HostLog : IScriptLogSink
{
    public const string HostSource = "scripthost";

    private readonly object _lock = new();
    private readonly ScriptLogLevel _minLevel;
    private readonly bool _console;
    private EngineClient? _engine;

    /// <param name="verbose">Mostra também as linhas de depuração.</param>
    /// <param name="console">Escreve no console (falso dentro do processo do jogo, onde o log é o da engine).</param>
    public HostLog(bool verbose, bool console = true)
    {
        _console = console;
        _minLevel = verbose ? ScriptLogLevel.Trace : ScriptLogLevel.Info;
    }

    /// <summary>Liga o envio ao núcleo (as linhas do host passam a ir também para <c>Engine.Log</c>).</summary>
    public void Attach(EngineClient engine) => Volatile.Write(ref _engine, engine);

    public void Debug(string message) => Host(ScriptLogLevel.Debug, message);

    public void Info(string message) => Host(ScriptLogLevel.Info, message);

    public void Warn(string message) => Host(ScriptLogLevel.Warn, message);

    public void Error(string message) => Host(ScriptLogLevel.Error, message);

    /// <summary>Escreve uma linha sem prefixo (saída do <c>--check</c>, tabelas).</summary>
    public void Plain(string line)
    {
        lock (_lock)
        {
            Console.Out.WriteLine(line);
        }
    }

    /// <inheritdoc />
    public void Write(ScriptLogLevel level, string source, string message)
    {
        if (!_console || level < _minLevel)
        {
            return;
        }

        var line = $"{DateTime.Now:HH:mm:ss.fff} {ScriptLog.LevelName(level),-5} [{source}] {message}";
        lock (_lock)
        {
            if (level >= ScriptLogLevel.Warn)
            {
                var previous = Console.ForegroundColor;
                Console.ForegroundColor = level == ScriptLogLevel.Error ? ConsoleColor.Red : ConsoleColor.Yellow;
                Console.Out.WriteLine(line);
                Console.ForegroundColor = previous;
            }
            else
            {
                Console.Out.WriteLine(line);
            }
        }
    }

    private void Host(ScriptLogLevel level, string message)
    {
        Write(level, HostSource, message);
        if (level >= ScriptLogLevel.Info)
        {
            Volatile.Read(ref _engine)?.PostLog(level, HostSource, message);
        }
    }
}
