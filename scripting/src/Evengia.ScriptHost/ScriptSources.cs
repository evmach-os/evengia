using System.Security.Cryptography;
using System.Text;

namespace Evengia.ScriptHost;

/// <summary>Arquivo de script lido do disco.</summary>
/// <param name="FullPath">Caminho absoluto (vai para o PDB e para as pilhas de exceção).</param>
/// <param name="RelativePath">Caminho relativo à pasta de scripts, com <c>/</c>.</param>
/// <param name="Text">Conteúdo.</param>
internal sealed record SourceFile(string FullPath, string RelativePath, string Text);

/// <summary>Conjunto de fontes lido de uma vez, com o hash do conteúdo (para pular recargas sem mudança).</summary>
/// <param name="Files">Arquivos, em ordem de caminho relativo.</param>
/// <param name="Hash">SHA-256 de caminhos + conteúdos.</param>
internal sealed record SourceSet(IReadOnlyList<SourceFile> Files, string Hash);

/// <summary>Encontra e lê os <c>.cs</c> da pasta de scripts (recursivo, sem <c>bin/</c>, <c>obj/</c> e pastas ocultas).</summary>
internal static class ScriptSources
{
    private static readonly StringComparison PathComparison =
        OperatingSystem.IsWindows() ? StringComparison.OrdinalIgnoreCase : StringComparison.Ordinal;

    /// <summary>Lê todos os scripts. Repete a leitura de um arquivo que o editor ainda esteja gravando.</summary>
    /// <exception cref="DirectoryNotFoundException">A pasta não existe.</exception>
    public static SourceSet Read(string root)
    {
        if (!Directory.Exists(root))
        {
            throw new DirectoryNotFoundException($"pasta de scripts não encontrada: {root}");
        }

        var files = Enumerate(root)
            .OrderBy(f => f.Relative, StringComparer.Ordinal)
            .Select(f => ReadWithRetry(f.Full) is { } text ? new SourceFile(f.Full, f.Relative, text) : null)
            .OfType<SourceFile>()
            .ToList();

        using var sha = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
        foreach (var file in files)
        {
            sha.AppendData(Encoding.UTF8.GetBytes(file.RelativePath));
            sha.AppendData([0]);
            sha.AppendData(Encoding.UTF8.GetBytes(file.Text));
            sha.AppendData([0]);
        }

        return new SourceSet(files, Convert.ToHexString(sha.GetHashAndReset()));
    }

    /// <summary>Há algum <c>.cs</c> de script na pasta?</summary>
    public static bool Any(string root) => Enumerate(root).Any();

    private static IEnumerable<(string Full, string Relative)> Enumerate(string root)
    {
        var options = new EnumerationOptions
        {
            RecurseSubdirectories = true,
            IgnoreInaccessible = true,
            MatchCasing = MatchCasing.CaseInsensitive,
            AttributesToSkip = FileAttributes.System,
        };
        return Directory.EnumerateFiles(root, "*.cs", options)
            .Select(path => (Full: Path.GetFullPath(path), Relative: Relative(root, path)))
            .Where(f => IsScriptPath(f.Relative));
    }

    /// <summary>Caminho relativo à pasta de scripts, com <c>/</c>.</summary>
    public static string Relative(string root, string path)
    {
        var relative = Path.GetRelativePath(root, path);
        return relative.Replace('\\', '/');
    }

    /// <summary>O caminho relativo é de um script (não está em <c>bin/</c>, <c>obj/</c> nem em pasta oculta)?</summary>
    public static bool IsScriptPath(string relative)
    {
        if (relative.StartsWith("../", StringComparison.Ordinal) || relative == "..")
        {
            return false;
        }

        var parts = relative.Split('/', StringSplitOptions.RemoveEmptyEntries);
        for (var i = 0; i < parts.Length - 1; i++)
        {
            var dir = parts[i];
            if (dir.StartsWith('.') || dir.Equals("bin", PathComparison) || dir.Equals("obj", PathComparison))
            {
                return false;
            }
        }

        return parts.Length > 0 && parts[^1].EndsWith(".cs", PathComparison) && !parts[^1].StartsWith('.');
    }

    /// <summary>Conteúdo do arquivo, ou nulo se ele sumiu entre a listagem e a leitura.</summary>
    private static string? ReadWithRetry(string path)
    {
        for (var attempt = 0; ; attempt++)
        {
            try
            {
                using var stream = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
                using var reader = new StreamReader(stream, Encoding.UTF8, detectEncodingFromByteOrderMarks: true);
                return reader.ReadToEnd();
            }
            catch (Exception ex) when (ex is FileNotFoundException or DirectoryNotFoundException)
            {
                return null;
            }
            catch (IOException) when (attempt < 10)
            {
                Thread.Sleep(15);
            }
        }
    }
}
