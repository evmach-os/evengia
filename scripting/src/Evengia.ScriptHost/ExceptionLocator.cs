using System.Diagnostics;
using System.Globalization;
using System.Reflection;

namespace Evengia.ScriptHost;

/// <summary>Quadro da pilha que está num arquivo de script.</summary>
/// <param name="File">Arquivo relativo à pasta de scripts.</param>
/// <param name="Line">Linha.</param>
/// <param name="Column">Coluna.</param>
/// <param name="Method">Método (<c>Tipo.Metodo</c>), ou vazio.</param>
internal sealed record ScriptFrame(string File, int Line, int Column, string Method)
{
    public override string ToString()
    {
        var method = Method.Length == 0 ? string.Empty : $" em {Method}";
        return string.Create(CultureInfo.InvariantCulture, $"{File}({Line},{Column}){method}");
    }
}

/// <summary>Acha, na pilha de uma exceção, a linha do script que a causou (o PDB em memória dá arquivo e linha).</summary>
internal static class ExceptionLocator
{
    /// <summary>A exceção de verdade (desembrulha <see cref="TargetInvocationException"/>).</summary>
    public static Exception Unwrap(Exception ex) =>
        ex is TargetInvocationException { InnerException: { } inner } ? inner : ex;

    /// <summary>
    /// Descreve a exceção: <c>Arquivo.cs(12,9) em Tipo.Metodo: NullReferenceException: mensagem</c>, com o caminho
    /// relativo à pasta de scripts. Usa o quadro mais interno que está num arquivo da pasta; se não houver, usa
    /// <paramref name="fallback"/> (o local da declaração do tipo).
    /// </summary>
    public static string Describe(Exception ex, string scriptsRoot, string fallback)
    {
        var root = Unwrap(ex);
        var where = Find(root, scriptsRoot)?.ToString() ?? fallback;
        var message = $"{where}: {root.GetType().Name}: {root.Message}";
        if (root.InnerException is { } cause)
        {
            message += $" (causa: {cause.GetType().Name}: {cause.Message})";
        }

        return message;
    }

    /// <summary>O quadro mais interno da pilha que está num arquivo da pasta de scripts, ou nulo.</summary>
    public static ScriptFrame? Find(Exception ex, string scriptsRoot)
    {
        StackFrame[] frames;
        try
        {
            frames = new StackTrace(Unwrap(ex), fNeedFileInfo: true).GetFrames();
        }
        catch (Exception)
        {
            return null;
        }

        var comparison = OperatingSystem.IsWindows() ? StringComparison.OrdinalIgnoreCase : StringComparison.Ordinal;
        var prefix = Path.TrimEndingDirectorySeparator(scriptsRoot) + Path.DirectorySeparatorChar;
        foreach (var frame in frames)
        {
            var file = frame.GetFileName();
            if (string.IsNullOrEmpty(file))
            {
                continue;
            }

            // Só a DLL de scripts exportada tem caminho relativo no PDB (já relativo à pasta de scripts).
            var relative = !Path.IsPathRooted(file);
            if (!relative && !Path.GetFullPath(file).StartsWith(prefix, comparison))
            {
                continue;
            }

            var method = frame.GetMethod();
            var name = method is null ? string.Empty : $"{method.DeclaringType?.Name}.{method.Name}";
            return new ScriptFrame(
                relative ? file : ScriptSources.Relative(scriptsRoot, file),
                frame.GetFileLineNumber(),
                Math.Max(1, frame.GetFileColumnNumber()),
                name);
        }

        return null;
    }
}
