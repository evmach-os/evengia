using System.Globalization;

namespace Evengia.ScriptHost;

/// <summary>Opções de linha de comando do <c>evengia-scripthost</c>.</summary>
internal sealed class HostOptions
{
    public const string Usage = """
        evengia-scripthost — host de scripts C# da Evengia (Roslyn + hot reload)

        Uso: evengia-scripthost [opções]
             evengia-scripthost --compilar <pasta-de-scripts> --saida <arquivo.dll>

          --engine <endereço>     API gRPC do núcleo (padrão: EVENGIA_API ou tcp://127.0.0.1:47960)
          --chave-stdin           a primeira linha da entrada padrão é a chave da API (o núcleo que abre o host manda assim).
                                  Sem ela: EVENGIA_API_CHAVE ou o .evengia/api.json do projeto da pasta de scripts
          --scripts <pasta>       pasta dos scripts .cs (padrão: ./scripts); subpastas bin/obj e ocultas são ignoradas.
                                  Se houver jogo.scripts.dll nela, roda a DLL: não compila nem observa os .cs
          --tick-every <N>        pede ao núcleo um tick a cada N passos (padrão: 1)
          --check                 só compila e imprime os diagnósticos (arquivo(linha,coluna): error CS0000: mensagem),
                                  com caminho relativo à pasta de scripts; sai com 1 se houver erro (não precisa do núcleo)
          --compilar <pasta>      compila os scripts da pasta em Release para a DLL de --saida, sem o núcleo; diagnósticos na
                                  saída de erro, no formato do --check; sai com 0 ou 1. Para exportar um jogo sem os .cs,
                                  ponha a DLL na pasta de scripts dele com o nome jogo.scripts.dll
          --saida <arquivo.dll>   onde gravar a DLL do --compilar (cria a pasta; em caso de erro, a DLL antiga fica)
          --once                  compila, conecta, chama OnStart, entrega o primeiro tick, chama OnStop e sai
          --debounce-ms <ms>      espera depois de salvar antes de recompilar (padrão: 100)
          --sync-timeout-ms <ms>  prazo das chamadas síncronas dos scripts (padrão: 1000)
          --parent-pid <pid>      encerra quando esse processo terminar (o núcleo que abriu o host)
          --verbose               mostra também as linhas de depuração
          --help                  esta ajuda

        Comandos no console (entrada padrão): recarregar, estado, sair.
        Códigos de saída: 0 ok; 1 erro de compilação (ou de gravação, no --compilar); 2 uso inválido; 3 núcleo inacessível (--once).
        """;

    public string EngineAddress { get; private set; } = Sdk.EngineAddress.Resolve(null);

    public string ScriptsDirectory { get; private set; } = Path.GetFullPath("scripts");

    /// <summary>A chave da API vem na primeira linha da entrada padrão.</summary>
    public bool KeyFromStdin { get; private set; }

    public uint TickEvery { get; private set; } = 1;

    public bool Check { get; private set; }

    public bool Once { get; private set; }

    /// <summary>Pasta a compilar para <see cref="Output"/> (<c>--compilar</c>); nulo = rodar os scripts.</summary>
    public string? CompileDirectory { get; private set; }

    /// <summary>DLL de saída do <c>--compilar</c>.</summary>
    public string? Output { get; private set; }

    public TimeSpan Debounce { get; private set; } = TimeSpan.FromMilliseconds(100);

    public TimeSpan SyncTimeout { get; private set; } = TimeSpan.FromSeconds(1);

    /// <summary>Tempo máximo de cada <c>OnTick</c> e <c>OnEvent</c>, em CPU.</summary>
    public TimeSpan CallLimit { get; private set; } = TimeSpan.FromMilliseconds(50);

    /// <summary>Tempo máximo na carga, na recarga e na parada, e da primeira chamada demorada de cada callback.</summary>
    public TimeSpan LoadLimit => TimeSpan.FromTicks(Math.Max(TimeSpan.FromMilliseconds(500).Ticks, CallLimit.Ticks));

    public int? ParentPid { get; private set; }

    public bool Verbose { get; private set; }

    public bool Help { get; private set; }

    /// <summary>Opções do host dentro do processo do jogo.</summary>
    public static HostOptions InProcess(string scripts, TimeSpan callLimit) => new()
    {
        ScriptsDirectory = Path.GetFullPath(scripts),
        CallLimit = callLimit,
    };

    /// <summary>Lê os argumentos. Devolve nulo e a mensagem de erro se forem inválidos.</summary>
    public static HostOptions? Parse(IReadOnlyList<string> args, out string? error)
    {
        var options = new HostOptions();
        error = null;
        for (var i = 0; i < args.Count; i++)
        {
            var arg = args[i];
            string? inline = null;
            var eq = arg.IndexOf('=', StringComparison.Ordinal);
            if (arg.StartsWith("--", StringComparison.Ordinal) && eq > 0)
            {
                inline = arg[(eq + 1)..];
                arg = arg[..eq];
            }

            string Value()
            {
                if (inline is not null)
                {
                    return inline;
                }

                if (i + 1 >= args.Count)
                {
                    throw new ArgumentException($"{arg} precisa de um valor");
                }

                return args[++i];
            }

            try
            {
                switch (arg)
                {
                    case "--engine":
                        options.EngineAddress = Sdk.EngineAddress.Resolve(Value());
                        _ = Sdk.EngineAddress.ToUri(options.EngineAddress);
                        break;
                    case "--scripts":
                        options.ScriptsDirectory = Path.GetFullPath(Value());
                        break;
                    case "--chave-stdin":
                        options.KeyFromStdin = true;
                        break;
                    case "--tick-every":
                        options.TickEvery = ParseUInt(arg, Value(), min: 1);
                        break;
                    case "--check":
                        options.Check = true;
                        break;
                    case "--compilar":
                        options.CompileDirectory = Path.GetFullPath(Value());
                        break;
                    case "--saida":
                        options.Output = Path.GetFullPath(Value());
                        break;
                    case "--once":
                        options.Once = true;
                        break;
                    case "--debounce-ms":
                        options.Debounce = TimeSpan.FromMilliseconds(ParseUInt(arg, Value(), min: 0));
                        break;
                    case "--sync-timeout-ms":
                        options.SyncTimeout = TimeSpan.FromMilliseconds(ParseUInt(arg, Value(), min: 10));
                        break;
                    case "--parent-pid":
                        options.ParentPid = (int)ParseUInt(arg, Value(), min: 1);
                        break;
                    case "--verbose" or "-v":
                        options.Verbose = true;
                        break;
                    case "--help" or "-h" or "-?" or "/?":
                        options.Help = true;
                        break;
                    default:
                        throw new ArgumentException($"opção desconhecida: {arg}");
                }
            }
            catch (Exception ex) when (ex is ArgumentException or FormatException)
            {
                error = ex.Message;
                return null;
            }
        }

        if (options.Check && options.Once)
        {
            error = "--check e --once não combinam";
            return null;
        }

        if ((options.CompileDirectory is null) != (options.Output is null))
        {
            error = "--compilar <pasta> e --saida <arquivo.dll> andam juntos";
            return null;
        }

        if (options.CompileDirectory is not null && (options.Check || options.Once))
        {
            error = "--compilar não combina com --check nem --once";
            return null;
        }

        if (options.Output is { } output && !output.EndsWith(".dll", StringComparison.OrdinalIgnoreCase))
        {
            error = $"--saida: \"{output}\" não termina em .dll";
            return null;
        }

        return options;
    }

    private static uint ParseUInt(string name, string text, uint min)
    {
        if (!uint.TryParse(text, NumberStyles.None, CultureInfo.InvariantCulture, out var value) || value < min)
        {
            throw new ArgumentException($"{name}: \"{text}\" não é um inteiro >= {min}");
        }

        return value;
    }
}
