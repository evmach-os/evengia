namespace Evengia.Sdk;

/// <summary>
/// O que um script enxerga do jogo: simulação, entidades, câmeras, cena (compositor), regras e variáveis, entrada,
/// som, interface, física, animação, efeitos, armas, IA, itens, corrida, necessidades, snapshots, mídia e log. Cada API tem a forma síncrona (prazo curto, para usar dentro do <see cref="IGameScript.OnTick"/>) e a
/// assíncrona (<c>...Async</c>, prazo longo, com <see cref="CancellationToken"/>). Falhas viram
/// <see cref="EngineException"/>.
/// </summary>
public sealed class ScriptContext
{
    private readonly EngineClient _engine;

    internal ScriptContext(EngineClient engine, string scriptName, IScriptLogSink sink, CancellationToken stopping)
    {
        ArgumentNullException.ThrowIfNull(engine);
        ArgumentException.ThrowIfNullOrWhiteSpace(scriptName);
        ArgumentNullException.ThrowIfNull(sink);
        _engine = engine;
        ScriptName = scriptName;
        Stopping = stopping;
        Log = new ScriptLog(engine, $"script:{scriptName}", sink);
        Engine = new EngineApi(engine);
        Sim = new SimulationApi(engine);
        Entities = new EntitiesApi(engine);
        Cameras = new CamerasApi(engine);
        Scene = new SceneApi(engine);
        Game = new GameApi(engine);
        Snapshots = new SnapshotsApi(engine);
        Media = new MediaApi(engine);
        Input = new InputApi(engine, () => Ticks);
        Audio = new AudioApi(engine);
        Ui = new UiApi(engine);
        Physics = new PhysicsApi(engine);
        Animation = new AnimationApi(engine);
        Effects = new EffectsApi(engine);
        Weapons = new WeaponsApi(engine);
        Ai = new AiApi(engine);
        Items = new ItemsApi(engine);
        Race = new RaceApi(engine);
        Needs = new NeedsApi(engine);
        Save = new SaveApi(Snapshots);
        Files = new FilesApi(stopping);
    }

    /// <summary>Nome do script (do <see cref="ScriptAttribute"/> ou da classe).</summary>
    public string ScriptName { get; }

    /// <summary>Log do script (console do host + núcleo).</summary>
    public ScriptLog Log { get; }

    /// <summary>Informações do núcleo e linhas de log dele.</summary>
    public EngineApi Engine { get; }

    /// <summary>Simulação: estado, play/pause/passo, velocidade, voltar, acelerar eras, partículas.</summary>
    public SimulationApi Sim { get; }

    /// <summary>Entidades: listar, obter, mover, remover, corpo, ações nomeadas, animações e músculos.</summary>
    public EntitiesApi Entities { get; }

    /// <summary>Câmeras: listar, ativar com transição, criar ou alterar.</summary>
    public CamerasApi Cameras { get; }

    /// <summary>Cena (compositor): operações com desfazer, histórico, carregar e salvar.</summary>
    public SceneApi Scene { get; }

    /// <summary>Jogo: variáveis, objetivos, condições, eventos e falas.</summary>
    public GameApi Game { get; }

    /// <summary>O mesmo que <see cref="Game"/> (regras de jogo: condições, objetivos, variáveis).</summary>
    public GameApi Rules => Game;

    /// <summary>Atalho para <see cref="GameApi.Vars"/>: <c>ctx.Vars.Get&lt;int&gt;("chaves")</c>.</summary>
    public VarsApi Vars => Game.Vars;

    /// <summary>Snapshots e replays.</summary>
    public SnapshotsApi Snapshots { get; }

    /// <summary>Capturas de tela.</summary>
    public MediaApi Media { get; }

    /// <summary>Entrada do jogador: teclas, botões, eixos e ações nomeadas.</summary>
    public InputApi Input { get; }

    /// <summary>Som: tocar, parar e escolher a música.</summary>
    public AudioApi Audio { get; }

    /// <summary>Interface do jogo: mostrar, esconder e listar telas.</summary>
    public UiApi Ui { get; }

    /// <summary>Física: raio, esfera varrida, sobreposição, chão, velocidade, impulso e teleporte.</summary>
    public PhysicsApi Physics { get; }

    /// <summary>Animação dos corpos.</summary>
    public AnimationApi Animation { get; }

    /// <summary>Efeitos: os mesmos das regras da cena, mais partículas, explosão, calor e emissores.</summary>
    public EffectsApi Effects { get; }

    /// <summary>Combate: atacar, recarregar, empunhar, ferir e estado de combate.</summary>
    public WeaponsApi Weapons { get; }

    /// <summary>Comando de personagens: andar até, seguir, parar, alertar o grupo e atacar.</summary>
    public AiApi Ai { get; }

    /// <summary>Itens: inventário, uso, fabricação, lojas e construção.</summary>
    public ItemsApi Items { get; }

    /// <summary>Corridas.</summary>
    public RaceApi Race { get; }

    /// <summary>Necessidades (fome, sede, fôlego...).</summary>
    public NeedsApi Needs { get; }

    /// <summary>Jogos salvos.</summary>
    public SaveApi Save { get; }

    /// <summary>Leitura de arquivos sem segurar o jogo.</summary>
    public FilesApi Files { get; }

    /// <summary>Passo da simulação do último evento entregue a este script.</summary>
    public ulong Step { get; internal set; }

    /// <summary>Tempo simulado do último evento entregue a este script, s.</summary>
    public double Time { get; internal set; }

    /// <summary>
    /// Tempo simulado perdido, s: a soma do <c>dt</c> dos <c>OnTick</c> interrompidos pelo tempo máximo desde o último que
    /// chegou ao fim. O tick seguinte não o recebe de volta no <c>dt</c>.
    /// </summary>
    public double LostTime { get; internal set; }

    /// <summary>Quantos ticks este script recebeu desde o último <see cref="IGameScript.OnStart"/>.</summary>
    public long Ticks { get; internal set; }

    /// <summary>Cancelado quando o script vai parar (antes do <see cref="IGameScript.OnStop"/>): passe às tarefas assíncronas.</summary>
    public CancellationToken Stopping { get; }

    /// <summary>Prazo das chamadas síncronas.</summary>
    public TimeSpan SyncTimeout => _engine.SyncTimeout;

    /// <summary>Endereço do núcleo (<c>tcp://127.0.0.1:47960</c>).</summary>
    public string EngineEndpoint => _engine.Address;
}
