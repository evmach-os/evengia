using System.Globalization;
using System.Text;
using Evengia.FakeEngine;

Console.OutputEncoding = Encoding.UTF8;

const string usage = """
    Evengia.FakeEngine — núcleo falso da Evengia (gRPC em memória) para demos e testes do host de scripts

    Uso: Evengia.FakeEngine [opções]

      --port <N>            porta gRPC em 127.0.0.1 (padrão: a de EVENGIA_API ou 47960; 0 = livre)
      --control-port <N>    abre a API HTTP/1 de controle (JSON) nessa porta (0 = livre)
      --step-hz <N>         passos por segundo (padrão 60)
      --pausado             começa pausada
      --sem-mundo-demo      sem o jogador andando, o gatilho do NPC, a chave e a alavanca
      --projeto <nome>      nome do projeto em GetInfo (padrão demo)
      --help                esta ajuda

    API de controle: GET /estado, /vars, /vars/{nome}, /scripts, /logs?max=N, /entidades, /operacoes, /acoes, /eventos, /jogo;
    POST /vars/{nome} (corpo: valor JSON), /entrada ({"jogador","teclas","mouse","botoes","eixos"}), /eventos ({"tipo","origem","alvo","dados"}), /play, /pausa, /sair.
    Comandos no console: sair.
    """;

var options = new FakeEngineOptions { Port = DefaultPort() };
try
{
    for (var i = 0; i < args.Length; i++)
    {
        string Value() => i + 1 < args.Length ? args[++i] : throw new ArgumentException($"{args[i]} precisa de um valor");
        int Int(string text) => int.TryParse(text, NumberStyles.None, CultureInfo.InvariantCulture, out var v) && v <= 65535
            ? v
            : throw new ArgumentException($"\"{text}\" não é uma porta válida");

        switch (args[i])
        {
            case "--port":
                options.Port = Int(Value());
                break;
            case "--control-port":
                options.ControlPort = Int(Value());
                break;
            case "--step-hz":
                options.StepHz = double.TryParse(Value(), NumberStyles.Float, CultureInfo.InvariantCulture, out var hz) && hz is >= 1 and <= 1000
                    ? hz
                    : throw new ArgumentException("--step-hz deve estar entre 1 e 1000");
                break;
            case "--pausado":
                options.AutoPlay = false;
                break;
            case "--sem-mundo-demo":
                options.DemoWorld = false;
                break;
            case "--projeto":
                options.ProjectName = Value();
                break;
            case "--help" or "-h":
                Console.Out.WriteLine(usage);
                return 0;
            default:
                throw new ArgumentException($"opção desconhecida: {args[i]}");
        }
    }
}
catch (ArgumentException ex)
{
    await Console.Error.WriteLineAsync($"Evengia.FakeEngine: {ex.Message}");
    return 2;
}

FakeEngineServer server;
try
{
    server = await FakeEngineServer.StartAsync(options);
}
catch (IOException ex)
{
    await Console.Error.WriteLineAsync($"Evengia.FakeEngine: {ex.Message}");
    return 1;
}

var control = server.ControlPort is int port ? $", controle em http://127.0.0.1:{port}" : string.Empty;
Console.Out.WriteLine($"FakeEngine ouvindo em {server.Address}{control} (pid {Environment.ProcessId}); {options.StepHz:0} passos/s, {(options.AutoPlay ? "rodando" : "pausada")}, mundo de demonstração {(options.DemoWorld ? "ligado" : "desligado")}");

Console.CancelKeyPress += (_, e) =>
{
    e.Cancel = true;
    _ = server.StopAsync();
};

var input = new Thread(() =>
{
    while (true)
    {
        string? line;
        try
        {
            line = Console.In.ReadLine();
        }
        catch (Exception ex) when (ex is IOException or ObjectDisposedException or InvalidOperationException)
        {
            return;
        }

        if (line is null)
        {
            return;
        }

        if (line.Trim().TrimStart('\uFEFF').ToLowerInvariant() is "sair" or "q" or "quit" or "exit")
        {
            _ = server.StopAsync();
            return;
        }
    }
})
{
    IsBackground = true,
    Name = "fake-console",
};
input.Start();

await server.Completion;
Console.Out.WriteLine("FakeEngine encerrada");
return 0;

static int DefaultPort()
{
    var env = Environment.GetEnvironmentVariable("EVENGIA_API");
    if (!string.IsNullOrWhiteSpace(env) && Uri.TryCreate(env.Replace("tcp://", "http://", StringComparison.OrdinalIgnoreCase), UriKind.Absolute, out var uri) && uri.Port > 0)
    {
        return uri.Port;
    }

    return 47960;
}
