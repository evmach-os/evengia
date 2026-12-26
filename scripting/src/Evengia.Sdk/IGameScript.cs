namespace Evengia.Sdk;

/// <summary>
/// Script de jogo. O host (<c>evengia-scripthost</c>) compila todos os <c>.cs</c> da pasta <c>scripts/</c> do projeto,
/// cria uma instância de cada classe concreta que implementa esta interface (construtor público sem parâmetros) e
/// chama os métodos abaixo, sempre na mesma thread e em sequência. Ao salvar um arquivo, o host recompila: se compilar,
/// chama <see cref="OnStop"/> nas instâncias antigas, troca o código e chama <see cref="OnStart"/> nas novas, com o
/// jogo rodando. Exceções lançadas aqui são registradas com arquivo e linha e não derrubam o host.
/// </summary>
/// <remarks>
/// Regras simples ficam declaradas na cena, sem código; scripts entram quando a regra não dá conta. Para não ter de
/// implementar os quatro métodos, herde de <see cref="GameScript"/>.
/// </remarks>
public interface IGameScript
{
    /// <summary>O script começou a rodar (host conectado ao núcleo, ou código novo depois de uma recarga).</summary>
    /// <param name="ctx">Contexto com as APIs do jogo.</param>
    void OnStart(ScriptContext ctx);

    /// <summary>
    /// Tick da simulação: um por passo, ou menos se os scripts passarem do orçamento de tempo do passo (aí o
    /// <paramref name="dt"/> vem acumulado; ver <see cref="ScriptPriority"/>). Use as chamadas síncronas das APIs aqui:
    /// têm prazo curto (<see cref="ScriptContext.SyncTimeout"/>).
    /// </summary>
    /// <param name="ctx">Contexto com as APIs do jogo.</param>
    /// <param name="dt">Tempo simulado desde o tick anterior, s.</param>
    void OnTick(ScriptContext ctx, float dt);

    /// <summary>Evento de jogo (tudo menos <c>tick</c>): gatilhos, objetivos, diálogo, física, eventos de outros scripts...</summary>
    /// <param name="ctx">Contexto com as APIs do jogo.</param>
    /// <param name="e">O evento.</param>
    void OnEvent(ScriptContext ctx, GameEvent e);

    /// <summary>O script vai parar (recarga, desconexão do núcleo ou fim do host). Solte o que pegou em <see cref="OnStart"/>.</summary>
    /// <param name="ctx">Contexto com as APIs do jogo (pode estar sem conexão, se o núcleo caiu).</param>
    void OnStop(ScriptContext ctx);
}

/// <summary>Base com implementações vazias de <see cref="IGameScript"/>: sobrescreva só o que precisar.</summary>
public abstract class GameScript : IGameScript
{
    /// <inheritdoc />
    public virtual void OnStart(ScriptContext ctx)
    {
    }

    /// <inheritdoc />
    public virtual void OnTick(ScriptContext ctx, float dt)
    {
    }

    /// <inheritdoc />
    public virtual void OnEvent(ScriptContext ctx, GameEvent e)
    {
    }

    /// <inheritdoc />
    public virtual void OnStop(ScriptContext ctx)
    {
    }
}

/// <summary>
/// Dá nome (e ordem) a um script. Sem o atributo, o nome é o da classe. Nomes repetidos são erro de compilação do
/// host (<c>EVS0002</c>).
/// </summary>
/// <param name="name">Nome do script (aparece nos logs, no estado reportado ao núcleo e nas mensagens de erro).</param>
[AttributeUsage(AttributeTargets.Class, AllowMultiple = false, Inherited = false)]
public sealed class ScriptAttribute(string name) : Attribute
{
    /// <summary>Nome do script.</summary>
    public string Name { get; } = name;

    /// <summary>Ordem de execução entre scripts (menor primeiro; empate pelo nome). Padrão 0.</summary>
    public int Order { get; set; }

    /// <summary>
    /// Prioridade no orçamento de tempo do passo. Padrão <see cref="ScriptPriority.Normal"/>.
    /// </summary>
    public ScriptPriority Priority { get; set; }

    /// <summary>
    /// De quantos em quantos passos o <c>OnTick</c> roda (padrão 1, todo passo). O <c>dt</c> traz o tempo de todos os
    /// passos desde a última vez. Scripts com o mesmo número se alternam, pela ordem de execução, para não caírem no
    /// mesmo passo. A conta é de passos, não de tempo: dá o mesmo em qualquer máquina. Eventos chegam sempre, e um
    /// script <see cref="ScriptPriority.Critical"/> roda em todo passo.
    /// </summary>
    public int Every { get; set; } = 1;
}

/// <summary>O que acontece com um script quando os scripts, juntos, passam do orçamento de tempo do passo.</summary>
public enum ScriptPriority
{
    /// <summary>O <c>OnTick</c> pode ficar para o passo seguinte, com o <c>dt</c> acumulado. Nenhum evento se perde.</summary>
    Normal = 0,

    /// <summary>
    /// Roda em todo passo e antes dos outros, sem esperar o orçamento: para controle do jogador (volante, mira). Use só
    /// no que precisa e mantenha curto: o passo espera por ele.
    /// </summary>
    Critical = 1,
}
