using System.IO.MemoryMappedFiles;

namespace Evengia.Sdk;

/// <summary>Partículas lidas da memória compartilhada.</summary>
/// <param name="Step">Passo da simulação em que o núcleo escreveu o quadro.</param>
/// <param name="WriteCounter">Contador de escrita do quadro.</param>
/// <param name="Positions">Posições intercaladas x, y, z (3 por partícula), m.</param>
/// <param name="Temperatures">Temperatura de cada partícula, °C.</param>
/// <param name="Materials">Id do material de cada partícula (<see cref="SharedMemoryReader.DeadMaterial"/> = slot livre).</param>
/// <param name="Consistent">
/// O quadro não mudou durante a leitura (contador igual antes e depois e par). Falso só se o núcleo escreveu sem
/// parar durante todas as tentativas.
/// </param>
/// <param name="TimeS">Tempo simulado do quadro, s.</param>
public sealed record SharedParticles(
    ulong Step,
    ulong WriteCounter,
    float[] Positions,
    float[] Temperatures,
    ushort[] Materials,
    bool Consistent,
    double TimeS = 0)
{
    /// <summary>Quantidade de slots (o índice é o id da partícula no núcleo; slots livres incluídos).</summary>
    public int Count => Materials.Length;

    /// <summary>O slot <paramref name="i"/> tem partícula viva.</summary>
    public bool IsAlive(int i) => Materials[i] != SharedMemoryReader.DeadMaterial;

    /// <summary>Posição da partícula <paramref name="i"/>.</summary>
    public Vec3 PositionOf(int i) => new(Positions[3 * i], Positions[(3 * i) + 1], Positions[(3 * i) + 2]);
}

/// <summary>
/// Leitor do arquivo de memória compartilhada das partículas (docs/CONTRACTS.md §8.2, layout v1). Cabeçalho de 64 bytes
/// little-endian: <c>EVSM</c> (0), versão u32 (4), contador de escrita u64 (8), passo u64 (16), quantidade u32 (24),
/// capacidade do arquivo u32 (28), sinais u32 (32; bit 0 = arquivo substituído), reservado u32 (36), tempo simulado f64
/// (40), reservado (48..64). Depois: <c>quantidade</c> × (x, y, z, temperatura) em f32 e <c>quantidade</c> × u16 de
/// material. O índice é o id da partícula no núcleo; slot livre tem material <see cref="DeadMaterial"/>. O contador
/// segue a convenção seqlock (ímpar = escrita em andamento): a leitura repete até pegar um quadro estável. Quando o
/// núcleo precisa de um arquivo maior, ele marca o bit 0 dos sinais e cria outro no mesmo caminho: o leitor reabre
/// sozinho.
/// </summary>
public sealed class SharedMemoryReader : IDisposable
{
    /// <summary>Tamanho do cabeçalho, bytes.</summary>
    public const int HeaderSize = 64;

    /// <summary>Versão de layout suportada.</summary>
    public const uint LayoutVersion = 1;

    /// <summary>Material de slot livre (partícula morta).</summary>
    public const ushort DeadMaterial = 0xFFFF;

    /// <summary>Bit dos sinais: este arquivo foi substituído por outro no mesmo caminho.</summary>
    public const uint FlagReplaced = 1;

    private const int MaxAttempts = 8;
    private static readonly uint s_magic = BitConverter.ToUInt32("EVSM"u8);

    private MemoryMappedFile _file;
    private MemoryMappedViewAccessor _view;

    private SharedMemoryReader(string path, MemoryMappedFile file, MemoryMappedViewAccessor view)
    {
        Path = path;
        _file = file;
        _view = view;
    }

    /// <summary>Caminho do arquivo.</summary>
    public string Path { get; }

    /// <summary>Abre o arquivo só para leitura (compartilhado com o núcleo, que escreve nele).</summary>
    /// <exception cref="IOException">Arquivo inexistente ou inacessível.</exception>
    /// <exception cref="InvalidDataException">Não é um arquivo <c>EVSM</c> v1.</exception>
    public static SharedMemoryReader Open(string path)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(path);
        var (file, view) = Map(path);
        return new SharedMemoryReader(path, file, view);
    }

    /// <summary>Lê o quadro atual.</summary>
    /// <exception cref="InvalidDataException">Quantidade de partículas maior que o arquivo (e reabrir não resolveu).</exception>
    public SharedParticles Read()
    {
        SharedParticles? last = null;
        var reopened = false;
        for (var attempt = 0; attempt < MaxAttempts; attempt++)
        {
            var before = _view.ReadUInt64(8);
            if ((before & 1) == 1)
            {
                Thread.SpinWait(64 << attempt);
                continue;
            }

            var count = (int)_view.ReadUInt32(24);
            var needed = HeaderSize + (16L * count) + (2L * count);
            var replaced = (_view.ReadUInt32(32) & FlagReplaced) != 0;
            if (replaced || needed > _view.Capacity)
            {
                if (reopened)
                {
                    throw new InvalidDataException($"memória compartilhada {Path}: {count} partículas não cabem em {_view.Capacity} bytes");
                }

                Reopen();
                reopened = true;
                attempt--;
                continue;
            }

            var step = _view.ReadUInt64(16);
            var time = _view.ReadDouble(40);
            var packed = new float[4 * count];
            _view.ReadArray(HeaderSize, packed, 0, packed.Length);
            var materials = new ushort[count];
            _view.ReadArray(HeaderSize + (16L * count), materials, 0, count);
            var after = _view.ReadUInt64(8);

            var positions = new float[3 * count];
            var temperatures = new float[count];
            for (var i = 0; i < count; i++)
            {
                positions[3 * i] = packed[4 * i];
                positions[(3 * i) + 1] = packed[(4 * i) + 1];
                positions[(3 * i) + 2] = packed[(4 * i) + 2];
                temperatures[i] = packed[(4 * i) + 3];
            }

            var consistent = before == after;
            last = new SharedParticles(step, after, positions, temperatures, materials, consistent, time);
            if (consistent)
            {
                return last;
            }
        }

        return last ?? new SharedParticles(_view.ReadUInt64(16), _view.ReadUInt64(8), [], [], [], false, _view.ReadDouble(40));
    }

    /// <summary>Fecha o mapeamento.</summary>
    public void Dispose()
    {
        _view.Dispose();
        _file.Dispose();
    }

    private static (MemoryMappedFile File, MemoryMappedViewAccessor View) Map(string path)
    {
        var stream = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
        MemoryMappedFile? file = null;
        try
        {
            if (stream.Length < HeaderSize)
            {
                throw new InvalidDataException($"memória compartilhada {path}: arquivo menor que o cabeçalho ({stream.Length} bytes)");
            }

            file = MemoryMappedFile.CreateFromFile(stream, null, 0, MemoryMappedFileAccess.Read, HandleInheritability.None, leaveOpen: false);
            var view = file.CreateViewAccessor(0, 0, MemoryMappedFileAccess.Read);
            try
            {
                CheckHeader(path, view);
            }
            catch
            {
                view.Dispose();
                throw;
            }

            return (file, view);
        }
        catch
        {
            if (file is null)
            {
                stream.Dispose();
            }
            else
            {
                file.Dispose();
            }

            throw;
        }
    }

    private static void CheckHeader(string path, MemoryMappedViewAccessor view)
    {
        var magic = view.ReadUInt32(0);
        if (magic != s_magic)
        {
            throw new InvalidDataException($"memória compartilhada {path}: cabeçalho não é EVSM");
        }

        var version = view.ReadUInt32(4);
        if (version != LayoutVersion)
        {
            throw new InvalidDataException($"memória compartilhada {path}: layout v{version} não suportado (só v{LayoutVersion})");
        }
    }

    /// <summary>Troca o mapeamento pelo arquivo que está agora no caminho (o núcleo criou um maior).</summary>
    private void Reopen()
    {
        var (file, view) = Map(Path);
        _view.Dispose();
        _file.Dispose();
        _file = file;
        _view = view;
    }
}
