namespace Evengia.Sdk;

/// <summary>
/// Jogos salvos, gravados como snapshots do mundo inteiro (<see cref="SnapshotsApi"/>). A lista inclui os snapshots
/// feitos pelo editor e pelo salvamento automático. Com o jogo andando prefira <see cref="SaveAsync"/>: guarda o mundo
/// deste instante e grava em disco sem segurar o passo; <see cref="Save"/> espera o disco.
/// </summary>
public sealed class SaveApi
{
    private readonly SnapshotsApi _snapshots;

    internal SaveApi(SnapshotsApi snapshots) => _snapshots = snapshots;

    /// <summary>Salva o jogo com o nome dado (substitui um igual).</summary>
    public SnapshotInfo Save(string name) => _snapshots.Save(name);

    /// <summary>Versão assíncrona de <see cref="Save"/>.</summary>
    public Task<SnapshotInfo> SaveAsync(string name, CancellationToken ct = default) => _snapshots.SaveAsync(name, ct);

    /// <summary>Carrega um jogo salvo.</summary>
    /// <exception cref="EngineException">Não existe (<see cref="EngineErrorKind.NotFound"/>) ou outra falha.</exception>
    public SimState Load(string name) => _snapshots.Load(name);

    /// <summary>Versão assíncrona de <see cref="Load"/>.</summary>
    public Task<SimState> LoadAsync(string name, CancellationToken ct = default) => _snapshots.LoadAsync(name, ct);

    /// <summary>Jogos salvos.</summary>
    public IReadOnlyList<SnapshotInfo> List() => _snapshots.List();

    /// <summary>Versão assíncrona de <see cref="List"/>.</summary>
    public Task<IReadOnlyList<SnapshotInfo>> ListAsync(CancellationToken ct = default) => _snapshots.ListAsync(ct);

    /// <summary>Existe um jogo salvo com esse nome?</summary>
    public bool Exists(string name) => List().Any(s => string.Equals(s.Name, name, StringComparison.Ordinal));
}
