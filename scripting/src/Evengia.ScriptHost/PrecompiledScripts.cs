using System.Collections.Immutable;
using System.Reflection;
using System.Reflection.Metadata;
using System.Reflection.Metadata.Ecma335;
using System.Reflection.PortableExecutable;
using Evengia.Sdk;

namespace Evengia.ScriptHost;

/// <summary>
/// Scripts já compilados (<c>evengia-scripthost --compilar</c>), como vão num jogo exportado. Nada aqui usa o Roslyn: um
/// host sem ele roda a DLL.
/// </summary>
internal static class PrecompiledScripts
{
    /// <summary>Nome da DLL procurada na pasta de scripts.</summary>
    public const string FileName = "jogo.scripts.dll";

    private const int MaxMissingShown = 5;

    private static readonly Assembly[] s_checked = [typeof(IGameScript).Assembly, typeof(Protocol.V1.Empty).Assembly];

    /// <summary>A DLL no formato de uma compilação; os scripts são achados na carga (<see cref="Find"/>).</summary>
    public static CompileResult AsResult(byte[] image) => new()
    {
        AssemblyName = FileName,
        PeImage = image,
        Diagnostics = [],
        Duration = TimeSpan.Zero,
    };

    /// <summary>
    /// Confere a DLL contra o SDK deste host e devolve os scripts, na ordem de execução. As regras de nome e construtor
    /// já foram conferidas na compilação.
    /// </summary>
    public static IReadOnlyList<ScriptTypeInfo> Find(Assembly assembly, byte[] image, List<ScriptDiagnostic> errors)
    {
        if (Incompatibility(assembly, image) is { } why)
        {
            errors.Add(Incompatible(why));
            return [];
        }

        Type[] types;
        try
        {
            types = assembly.GetTypes();
        }
        catch (ReflectionTypeLoadException ex)
        {
            // Por exemplo: a interface do SDK ganhou um método que a classe do script não tem.
            errors.Add(Incompatible(ex.LoaderExceptions.FirstOrDefault(e => e is not null)?.Message ?? ex.Message));
            return [];
        }

        return types
            .Where(t => t is { IsClass: true, IsAbstract: false, ContainsGenericParameters: false } && typeof(IGameScript).IsAssignableFrom(t))
            .Select(t =>
            {
                var attribute = t.GetCustomAttribute<ScriptAttribute>(inherit: false);
                var critical = attribute?.Priority == ScriptPriority.Critical;
                var every = critical ? 1 : Math.Max(1, attribute?.Every ?? 1);
                return new ScriptTypeInfo(t.FullName!, attribute?.Name.Trim() ?? t.Name, attribute?.Order ?? 0, FileName, 0, 0, critical, every);
            })
            .OrderBy(s => s.Order)
            .ThenBy(s => s.Name, StringComparer.Ordinal)
            .ToList();
    }

    private static ScriptDiagnostic Incompatible(string why) => new(
        "error",
        "EVS0010",
        $"{FileName} foi compilada contra um SDK incompatível com o deste host: {why}. Compile os scripts de novo com o evengia-scripthost desta versão (--compilar)",
        FileName,
        0,
        0);

    /// <summary>
    /// Procura no SDK (e no protocolo) deste host cada tipo e membro que a DLL usa. Sem isso, a falta só apareceria no
    /// meio do jogo, na primeira chamada. Devolve o que falta, ou nulo.
    /// </summary>
    private static string? Incompatibility(Assembly assembly, byte[] image)
    {
        using var pe = new PEReader(ImmutableArray.Create(image));
        var reader = pe.GetMetadataReader();
        foreach (var handle in reader.AssemblyReferences)
        {
            var reference = reader.GetAssemblyReference(handle);
            var ours = s_checked.FirstOrDefault(a => a.GetName().Name == reader.GetString(reference.Name))?.GetName();
            if (ours?.Version is { } version && (reference.Version.Major != version.Major || reference.Version > version))
            {
                return $"ela pede {ours.Name} {reference.Version} e este host tem {version}";
            }
        }

        var missing = new SortedSet<string>(StringComparer.Ordinal);
        foreach (var handle in reader.TypeReferences)
        {
            if (IsOurs(reader, handle) && !Resolves(assembly.ManifestModule, handle))
            {
                missing.Add(NameOf(reader, handle));
            }
        }

        foreach (var handle in reader.MemberReferences)
        {
            var member = reader.GetMemberReference(handle);
            if (member.Parent.Kind != HandleKind.TypeReference)
            {
                continue;
            }

            var parent = (TypeReferenceHandle)member.Parent;
            var type = NameOf(reader, parent);
            if (IsOurs(reader, parent) && !missing.Contains(type) && !Resolves(assembly.ManifestModule, handle))
            {
                missing.Add($"{type}.{reader.GetString(member.Name)}");
            }
        }

        if (missing.Count == 0)
        {
            return null;
        }

        var more = missing.Count > MaxMissingShown ? $" e mais {missing.Count - MaxMissingShown}" : string.Empty;
        return $"falta (ou mudou de assinatura) {string.Join(", ", missing.Take(MaxMissingShown))}{more}";
    }

    private static bool Resolves(Module module, EntityHandle handle)
    {
        try
        {
            _ = module.ResolveMember(MetadataTokens.GetToken(handle));
            return true;
        }
        catch (Exception ex) when (ex is TypeLoadException or MissingMemberException or FileNotFoundException or FileLoadException)
        {
            return false;
        }
    }

    private static bool IsOurs(MetadataReader reader, TypeReferenceHandle handle)
    {
        var scope = reader.GetTypeReference(handle).ResolutionScope;
        return scope.Kind switch
        {
            // Tipo aninhado: vale o assembly do tipo de fora.
            HandleKind.TypeReference => IsOurs(reader, (TypeReferenceHandle)scope),
            HandleKind.AssemblyReference => s_checked.Any(a =>
                a.GetName().Name == reader.GetString(reader.GetAssemblyReference((AssemblyReferenceHandle)scope).Name)),
            _ => false,
        };
    }

    private static string NameOf(MetadataReader reader, TypeReferenceHandle handle)
    {
        var type = reader.GetTypeReference(handle);
        var name = reader.GetString(type.Name);
        if (type.ResolutionScope.Kind == HandleKind.TypeReference)
        {
            return $"{NameOf(reader, (TypeReferenceHandle)type.ResolutionScope)}.{name}";
        }

        return type.Namespace.IsNil ? name : $"{reader.GetString(type.Namespace)}.{name}";
    }
}
