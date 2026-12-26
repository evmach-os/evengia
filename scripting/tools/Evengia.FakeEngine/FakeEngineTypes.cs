namespace Evengia.FakeEngine;

/// <summary>Opções da <see cref="FakeEngineServer"/>.</summary>
public sealed class FakeEngineOptions
{
    /// <summary>Porta gRPC em 127.0.0.1 (0 = uma porta livre qualquer). Padrão 47960.</summary>
    public int Port { get; set; } = 47960;

    /// <summary>Porta da API HTTP/1 de controle em 127.0.0.1 (nulo = sem controle; 0 = porta livre).</summary>
    public int? ControlPort { get; set; }

    /// <summary>Passos de simulação por segundo de tempo real (com velocidade 1). Padrão 60.</summary>
    public double StepHz { get; set; } = 60;

    /// <summary>Começa rodando (play). Padrão sim.</summary>
    public bool AutoPlay { get; set; } = true;

    /// <summary>
    /// Mundo de demonstração vivo: o jogador anda de um lado para o outro, passa pelo gatilho do NPC
    /// (<c>trigger.enter</c>/<c>trigger.exit</c>), pega a chave (<c>chaves</c> += 1, <c>item.coletado</c>) e aperta
    /// <c>interagir</c> ao passar pela alavanca. Padrão sim.
    /// </summary>
    public bool DemoWorld { get; set; } = true;

    /// <summary>Nome do projeto informado em <c>GetInfo</c>.</summary>
    public string ProjectName { get; set; } = "demo";

    /// <summary>Destino das linhas de log da FakeEngine (nulo = console; use <c>_ =&gt; { }</c> para silenciar).</summary>
    public Action<string>? Output { get; set; }
}

/// <summary>Entrada de um jogador, para <see cref="FakeEngineServer.SetInput"/>.</summary>
/// <param name="Keys">Teclas mantidas.</param>
/// <param name="MouseButtons">Botões do mouse mantidos.</param>
/// <param name="PadButtons">Botões do controle mantidos.</param>
/// <param name="PadAxes">Eixos do controle, -1..1.</param>
public sealed record FakeInput(
    IReadOnlyCollection<string> Keys,
    IReadOnlyCollection<string> MouseButtons,
    IReadOnlyCollection<string> PadButtons,
    IReadOnlyDictionary<string, float> PadAxes)
{
    /// <summary>Nada pressionado.</summary>
    public static FakeInput None { get; } = new([], [], [], new Dictionary<string, float>());
}

/// <summary>Linha de log recebida (<c>Engine.Log</c>) ou gerada pela FakeEngine.</summary>
/// <param name="Time">Quando.</param>
/// <param name="Level">trace, debug, info, warn ou error.</param>
/// <param name="Source">Fonte (por exemplo <c>script:contador</c>).</param>
/// <param name="Message">Mensagem.</param>
public sealed record FakeLogLine(DateTimeOffset Time, string Level, string Source, string Message)
{
    /// <summary>Texto: <c>HH:mm:ss.fff nível [fonte] mensagem</c>.</summary>
    public override string ToString() => $"{Time:HH:mm:ss.fff} {Level,-5} [{Source}] {Message}";
}

/// <summary>Diagnóstico reportado pelo host de scripts.</summary>
/// <param name="File">Arquivo relativo à pasta de scripts.</param>
/// <param name="Line">Linha.</param>
/// <param name="Column">Coluna.</param>
/// <param name="Severity">error ou warning.</param>
/// <param name="Code">Código.</param>
/// <param name="Message">Mensagem.</param>
public sealed record FakeDiagnostic(string File, int Line, int Column, string Severity, string Code, string Message)
{
    /// <summary>Formato de compilador.</summary>
    public override string ToString() => $"{File}({Line},{Column}): {Severity} {Code}: {Message}";
}

/// <summary>Último estado reportado pelo host de scripts (<c>Scripts.ReportStatus</c>).</summary>
/// <param name="Host">Nome do host.</param>
/// <param name="State">ok ou error.</param>
/// <param name="Scripts">Scripts rodando.</param>
/// <param name="Diagnostics">Diagnósticos da última compilação.</param>
/// <param name="LastReloadMs">Duração da última recarga, ms.</param>
/// <param name="ReloadCount">Recargas a quente.</param>
/// <param name="ReceivedAt">Quando chegou.</param>
/// <param name="Sequence">Número do relatório (cresce a cada um).</param>
public sealed record FakeScriptStatus(
    string Host,
    string State,
    IReadOnlyList<string> Scripts,
    IReadOnlyList<FakeDiagnostic> Diagnostics,
    long LastReloadMs,
    uint ReloadCount,
    DateTimeOffset ReceivedAt,
    long Sequence);

/// <summary>Ação nomeada recebida (<c>Entities.SendAction</c>).</summary>
/// <param name="Entity">Entidade.</param>
/// <param name="Action">Ação.</param>
/// <param name="Value">Valor.</param>
/// <param name="X">Eixo X.</param>
/// <param name="Y">Eixo Y.</param>
/// <param name="Params">Parâmetros.</param>
/// <param name="Step">Passo em que chegou.</param>
public sealed record FakeAction(string Entity, string Action, float Value, float X, float Y, IReadOnlyDictionary<string, object?> Params, ulong Step);

/// <summary>Evento de jogo (disparado por cliente ou pelo mundo de demonstração).</summary>
/// <param name="Type">Tipo.</param>
/// <param name="Source">Origem.</param>
/// <param name="Target">Alvo.</param>
/// <param name="Data">Dados.</param>
/// <param name="Step">Passo.</param>
/// <param name="Time">Tempo simulado, s.</param>
public sealed record FakeEvent(string Type, string Source, string Target, IReadOnlyDictionary<string, object?> Data, ulong Step, double Time);

/// <summary>Operação de cena aplicada (<c>Scene.ApplyOps</c>).</summary>
/// <param name="Author">Autor.</param>
/// <param name="Variant">Variante (PlacePrefab, SetProp...).</param>
/// <param name="Json">JSON recebido.</param>
/// <param name="Interpreted">A FakeEngine entendeu e aplicou no mundo falso (senão só registrou).</param>
/// <param name="Step">Passo.</param>
public sealed record FakeAppliedOp(string Author, string Variant, string Json, bool Interpreted, ulong Step);
