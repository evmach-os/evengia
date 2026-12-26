using System.Collections.Immutable;
using System.Diagnostics;
using System.Globalization;
using System.Text;
using Evengia.Sdk;
using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.CSharp;
using Microsoft.CodeAnalysis.Emit;
using Microsoft.CodeAnalysis.Text;

namespace Evengia.ScriptHost;

/// <summary>Diagnóstico de compilação com caminho relativo à pasta de scripts e linha/coluna a partir de 1.</summary>
/// <param name="Severity"><c>error</c> ou <c>warning</c>.</param>
/// <param name="Code">Código (CS0103, EVS0001...).</param>
/// <param name="Message">Mensagem (em português quando o Roslyn tem a tradução).</param>
/// <param name="File">Arquivo relativo à pasta de scripts, com <c>/</c> (vazio se não tem local).</param>
/// <param name="Line">Linha, a partir de 1 (0 se não tem local).</param>
/// <param name="Column">Coluna, a partir de 1 (0 se não tem local).</param>
internal sealed record ScriptDiagnostic(string Severity, string Code, string Message, string File, int Line, int Column)
{
    public bool IsError => Severity == "error";

    /// <summary>Formato de compilador: <c>arquivo(linha,coluna): error CS0000: mensagem</c>.</summary>
    public override string ToString()
    {
        var where = File.Length == 0 ? "scripts" : string.Create(CultureInfo.InvariantCulture, $"{File}({Line},{Column})");
        return $"{where}: {Severity} {Code}: {Message}";
    }
}

/// <summary>Um script encontrado na compilação.</summary>
/// <param name="TypeName">Nome completo de reflexão do tipo (<c>Namespace.Tipo</c>, aninhados com <c>+</c>).</param>
/// <param name="Name">Nome do script (do <see cref="ScriptAttribute"/> ou da classe).</param>
/// <param name="Order">Ordem de execução.</param>
/// <param name="File">Arquivo relativo à pasta de scripts.</param>
/// <param name="Line">Linha da declaração.</param>
/// <param name="Column">Coluna da declaração.</param>
/// <param name="Critical">Roda em todo passo (<see cref="ScriptPriority.Critical"/>).</param>
/// <param name="Every">De quantos em quantos passos o tick roda (<see cref="ScriptAttribute.Every"/>).</param>
internal sealed record ScriptTypeInfo(string TypeName, string Name, int Order, string File, int Line, int Column, bool Critical, int Every)
{
    public string Location => string.Create(CultureInfo.InvariantCulture, $"{File}({Line},{Column})");
}

/// <summary>Resultado da compilação.</summary>
internal sealed class CompileResult
{
    public required string AssemblyName { get; init; }

    public byte[]? PeImage { get; init; }

    public byte[]? PdbImage { get; init; }

    public required IReadOnlyList<ScriptDiagnostic> Diagnostics { get; init; }

    public IReadOnlyList<ScriptTypeInfo> Scripts { get; init; } = [];

    public required TimeSpan Duration { get; init; }

    public bool Success => PeImage is not null && !Diagnostics.Any(d => d.IsError);

    public int ErrorCount => Diagnostics.Count(d => d.IsError);

    public int WarningCount => Diagnostics.Count(d => !d.IsError);
}

/// <summary>
/// Compila todos os scripts num único assembly em memória com Roslyn. Referências: os assemblies confiáveis do
/// processo (TPA: a plataforma .NET e as dependências do host, inclusive <c>Evengia.Sdk</c>). Também confere as
/// regras dos scripts (construtor público sem parâmetros, nomes únicos) e devolve erros com arquivo e linha. Nunca
/// lança por erro no código do script.
/// </summary>
internal sealed class ScriptCompiler
{
    /// <summary>Usings globais injetados em todo script (repetir no arquivo não dá aviso).</summary>
    public static readonly IReadOnlyList<string> GlobalUsings =
    [
        "System",
        "System.Collections.Generic",
        "System.Linq",
        "System.Threading",
        "System.Threading.Tasks",
        "Evengia.Sdk",
    ];

    /// <summary>Prefixo do nome do assembly de cada versão (<c>Evengia.Scripts.v3.&lt;guid&gt;</c>).</summary>
    public const string AssemblyPrefix = "Evengia.Scripts";

    private const string GlobalUsingsPath = "<usings-globais>.g.cs";
    private static readonly CultureInfo s_messages = CultureInfo.GetCultureInfo("pt-BR");

    private static readonly Lazy<ImmutableArray<MetadataReference>> s_references =
        new(BuildReferences, LazyThreadSafetyMode.ExecutionAndPublication);

    // Ruído comum: usings repetidos dos globais e unificação de versões de facades.
    private static readonly ImmutableDictionary<string, ReportDiagnostic> s_suppressed =
        new Dictionary<string, ReportDiagnostic>
        {
            ["CS8933"] = ReportDiagnostic.Suppress,
            ["CS0105"] = ReportDiagnostic.Suppress,
            ["CS1701"] = ReportDiagnostic.Suppress,
            ["CS1702"] = ReportDiagnostic.Suppress,
            ["CS1705"] = ReportDiagnostic.Suppress,
            ["CS8019"] = ReportDiagnostic.Suppress,
        }.ToImmutableDictionary();

    private readonly string _root;
    private readonly CSharpParseOptions _parseOptions;
    private readonly CSharpCompilationOptions _compilationOptions;
    private readonly SyntaxTree _globalUsings;
    private readonly Lazy<CSharpCompilation> _anchor;

    public ScriptCompiler(string scriptsRoot)
    {
        _root = scriptsRoot;
        _parseOptions = new CSharpParseOptions(
            LanguageVersion.Latest,
            DocumentationMode.None,
            SourceCodeKind.Regular,
            ["EVENGIA", "EVENGIA_SCRIPT"]);
        _compilationOptions = new CSharpCompilationOptions(OutputKind.DynamicallyLinkedLibrary)
            // Otimizado também ao editar: em Debug o .NET nunca melhora o código, e o passo do jogo espera por ele.
            .WithOptimizationLevel(OptimizationLevel.Release)
            .WithNullableContextOptions(NullableContextOptions.Enable)
            .WithConcurrentBuild(true)
            .WithDeterministic(false)
            .WithSpecificDiagnosticOptions(s_suppressed);
        var usings = new StringBuilder();
        foreach (var u in GlobalUsings)
        {
            usings.Append("global using ").Append(u).AppendLine(";");
        }

        _globalUsings = CSharpSyntaxTree.ParseText(SourceText.From(usings.ToString(), Encoding.UTF8), _parseOptions, GlobalUsingsPath);

        // Âncora: uma compilação mínima, já ligada às referências, mantida viva. O Roslyn guarda os símbolos das ~200
        // referências num cache fraco por metadado; sem a âncora, o GC da confirmação de descarga esvaziaria esse cache
        // e cada recarga gastaria ~150 ms religando tudo. Com ela, a compilação de uma recarga cai para dezenas de ms.
        _anchor = new Lazy<CSharpCompilation>(
            () =>
            {
                var anchor = CSharpCompilation.Create($"{AssemblyPrefix}.Ancora", [_globalUsings], s_references.Value, _compilationOptions);
                _ = anchor.GetTypeByMetadataName(typeof(IGameScript).FullName!);
                _ = anchor.GetTypeByMetadataName(typeof(object).FullName!);
                return anchor;
            },
            LazyThreadSafetyMode.ExecutionAndPublication);
    }

    /// <summary>Carrega as referências e faz uma compilação mínima (a primeira é bem mais lenta).</summary>
    public void WarmUp()
    {
        Compile([new SourceFile(Path.Combine(_root, "__aquecimento.cs"), "__aquecimento.cs", "public sealed class __Aquecimento : Evengia.Sdk.GameScript { }")]);
    }

    /// <summary>Compila os arquivos num assembly em memória (com PDB portátil, para linhas nas pilhas de exceção).</summary>
    /// <param name="files">Fontes.</param>
    /// <param name="releaseName">
    /// Nome do assembly para exportar: compila em Release, com o PDB dentro da DLL e só caminhos relativos nele (não
    /// leva as pastas de quem compilou). Nulo = versão de desenvolvimento.
    /// </param>
    public CompileResult Compile(IReadOnlyList<SourceFile> files, string? releaseName = null)
    {
        // Nome único por versão: cada uma vai para o seu AssemblyLoadContext sem colidir com a que está descarregando.
        var assemblyName = releaseName ?? $"{AssemblyPrefix}.{Guid.NewGuid():N}";
        var release = releaseName is not null;
        var options = release
            ? _compilationOptions.WithDeterministic(true)
            : _compilationOptions;
        var sw = Stopwatch.StartNew();
        try
        {
            _ = _anchor.Value;
            var trees = new List<SyntaxTree>(files.Count + 1) { _globalUsings };
            trees.AddRange(files.Select(f => CSharpSyntaxTree.ParseText(SourceText.From(f.Text, Encoding.UTF8), _parseOptions, release ? f.RelativePath : f.FullPath)));
            var compilation = CSharpCompilation.Create(assemblyName, trees, s_references.Value, options);

            using var pe = new MemoryStream();
            using var pdb = new MemoryStream();
            var emit = compilation.Emit(
                pe,
                release ? null : pdb,
                options: new EmitOptions(debugInformationFormat: release ? DebugInformationFormat.Embedded : DebugInformationFormat.PortablePdb));
            var diagnostics = emit.Diagnostics
                .Where(d => d.Severity is DiagnosticSeverity.Error or DiagnosticSeverity.Warning && !d.IsSuppressed)
                .Select(ToDiagnostic)
                .ToList();
            // As regras dos scripts são conferidas mesmo com erro de compilação: a validação mostra tudo de uma vez.
            var scripts = FindScripts(compilation, diagnostics);
            if (!emit.Success)
            {
                return Done(assemblyName, null, null, diagnostics, [], sw);
            }

            if (diagnostics.Any(d => d.IsError))
            {
                return Done(assemblyName, null, null, diagnostics, [], sw);
            }

            var (image, symbols) = ScriptInstrumenter.Apply(pe.ToArray(), release ? null : pdb.ToArray());
            return Done(assemblyName, image, symbols, diagnostics, scripts, sw);
        }
        catch (Exception ex)
        {
            return Done(
                assemblyName,
                null,
                null,
                [new ScriptDiagnostic("error", "EVS0000", $"falha interna do compilador: {ex.GetType().Name}: {ex.Message}", string.Empty, 0, 0)],
                [],
                sw);
        }
    }

    private static CompileResult Done(
        string name,
        byte[]? pe,
        byte[]? pdb,
        List<ScriptDiagnostic> diagnostics,
        IReadOnlyList<ScriptTypeInfo> scripts,
        Stopwatch sw)
    {
        sw.Stop();
        var ordered = diagnostics
            .OrderBy(d => d.IsError ? 0 : 1)
            .ThenBy(d => d.File, StringComparer.Ordinal)
            .ThenBy(d => d.Line)
            .ThenBy(d => d.Column)
            .ToList();
        return new CompileResult
        {
            AssemblyName = name,
            PeImage = pe,
            PdbImage = pdb,
            Diagnostics = ordered,
            Scripts = scripts,
            Duration = sw.Elapsed,
        };
    }

    /// <summary>
    /// Acha as classes de script e confere as regras: <c>EVS0001</c> sem construtor público sem parâmetros,
    /// <c>EVS0002</c> nome repetido, <c>EVS0003</c> classe genérica, <c>EVS0004</c> nome vazio; aviso <c>EVS0100</c>
    /// para <c>[Script]</c> numa classe que não é script.
    /// </summary>
    private List<ScriptTypeInfo> FindScripts(CSharpCompilation compilation, List<ScriptDiagnostic> diagnostics)
    {
        var iface = compilation.GetTypeByMetadataName(typeof(IGameScript).FullName!);
        var attribute = compilation.GetTypeByMetadataName(typeof(ScriptAttribute).FullName!);
        var result = new List<ScriptTypeInfo>();
        if (iface is null)
        {
            diagnostics.Add(new ScriptDiagnostic("error", "EVS0000", "Evengia.Sdk não está nas referências do compilador", string.Empty, 0, 0));
            return result;
        }

        var byName = new Dictionary<string, ScriptTypeInfo>(StringComparer.Ordinal);
        foreach (var type in AllSourceTypes(compilation.Assembly.GlobalNamespace))
        {
            var attr = type.GetAttributes().FirstOrDefault(a => SymbolEqualityComparer.Default.Equals(a.AttributeClass, attribute));
            var (file, line, column) = LocationOf(type.Locations.FirstOrDefault(l => l.IsInSource));
            var isScript = type.TypeKind == TypeKind.Class && type.AllInterfaces.Contains(iface, SymbolEqualityComparer.Default);
            if (!isScript)
            {
                if (attr is not null)
                {
                    diagnostics.Add(new ScriptDiagnostic("warning", "EVS0100", $"'{type.Name}' tem [Script] mas não implementa IGameScript (não vai rodar)", file, line, column));
                }

                continue;
            }

            if (type.IsAbstract)
            {
                continue;
            }

            if (type.IsGenericType || type.ContainingType is { IsGenericType: true })
            {
                diagnostics.Add(new ScriptDiagnostic("error", "EVS0003", $"o script '{type.Name}' é genérico: o host não sabe com que tipos instanciá-lo", file, line, column));
                continue;
            }

            if (!type.InstanceConstructors.Any(c => c.Parameters.Length == 0 && c.DeclaredAccessibility == Accessibility.Public))
            {
                diagnostics.Add(new ScriptDiagnostic("error", "EVS0001", $"o script '{type.Name}' precisa de um construtor público sem parâmetros", file, line, column));
                continue;
            }

            var name = type.Name;
            var order = 0;
            var critical = false;
            var every = 1;
            if (attr is not null)
            {
                name = attr.ConstructorArguments.Length > 0 ? attr.ConstructorArguments[0].Value as string ?? string.Empty : string.Empty;
                foreach (var named in attr.NamedArguments)
                {
                    if (named.Key == nameof(ScriptAttribute.Order) && named.Value.Value is int o)
                    {
                        order = o;
                    }
                    else if (named.Key == nameof(ScriptAttribute.Priority) && named.Value.Value is int p)
                    {
                        critical = p == (int)ScriptPriority.Critical;
                    }
                    else if (named.Key == nameof(ScriptAttribute.Every) && named.Value.Value is int n)
                    {
                        every = n;
                    }
                }

                if (every < 1)
                {
                    diagnostics.Add(new ScriptDiagnostic("error", "EVS0022", $"Every do script '{type.Name}' é {every}: use 1 ou mais passos", file, line, column));
                    continue;
                }

                if (critical && every > 1)
                {
                    diagnostics.Add(new ScriptDiagnostic("warning", "EVS0023", $"o script '{type.Name}' é crítico e roda em todo passo: Every = {every} não vale", file, line, column));
                    every = 1;
                }

                if (string.IsNullOrWhiteSpace(name))
                {
                    diagnostics.Add(new ScriptDiagnostic("error", "EVS0004", $"o nome em [Script] de '{type.Name}' está vazio", file, line, column));
                    continue;
                }

                name = name.Trim();
            }

            var info = new ScriptTypeInfo(MetadataName(type), name, order, file, line, column, critical, every);
            if (byName.TryGetValue(name, out var other))
            {
                diagnostics.Add(new ScriptDiagnostic("error", "EVS0002", $"já existe um script chamado \"{name}\" em {other.Location}", file, line, column));
                continue;
            }

            byName[name] = info;
            result.Add(info);
        }

        return result
            .OrderBy(s => s.Order)
            .ThenBy(s => s.Name, StringComparer.Ordinal)
            .ToList();
    }

    private static IEnumerable<INamedTypeSymbol> AllSourceTypes(INamespaceSymbol root)
    {
        var pending = new Stack<INamespaceOrTypeSymbol>();
        pending.Push(root);
        while (pending.Count > 0)
        {
            foreach (var member in pending.Pop().GetMembers())
            {
                if (member is INamespaceSymbol ns)
                {
                    pending.Push(ns);
                }
                else if (member is INamedTypeSymbol type && type.Locations.Any(l => l.IsInSource))
                {
                    pending.Push(type);
                    yield return type;
                }
            }
        }
    }

    private static string MetadataName(INamedTypeSymbol type)
    {
        if (type.ContainingType is { } outer)
        {
            return MetadataName(outer) + "+" + type.MetadataName;
        }

        var ns = type.ContainingNamespace;
        return ns is null || ns.IsGlobalNamespace ? type.MetadataName : ns.ToDisplayString() + "." + type.MetadataName;
    }

    private ScriptDiagnostic ToDiagnostic(Diagnostic d)
    {
        var (file, line, column) = LocationOf(d.Location);
        var severity = d.Severity == DiagnosticSeverity.Error ? "error" : "warning";
        return new ScriptDiagnostic(severity, d.Id, d.GetMessage(s_messages), file, line, column);
    }

    private (string File, int Line, int Column) LocationOf(Location? location)
    {
        if (location is null || !location.IsInSource)
        {
            return (string.Empty, 0, 0);
        }

        var span = location.GetMappedLineSpan();
        var path = span.Path;
        var file = string.IsNullOrEmpty(path) || path == GlobalUsingsPath || !Path.IsPathRooted(path) ? path ?? string.Empty : ScriptSources.Relative(_root, path);
        return (file, span.StartLinePosition.Line + 1, span.StartLinePosition.Character + 1);
    }

    private static ImmutableArray<MetadataReference> BuildReferences()
    {
        var byName = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        if (AppContext.GetData("TRUSTED_PLATFORM_ASSEMBLIES") is string tpa)
        {
            foreach (var path in tpa.Split(Path.PathSeparator, StringSplitOptions.RemoveEmptyEntries))
            {
                if (path.EndsWith(".dll", StringComparison.OrdinalIgnoreCase))
                {
                    byName.TryAdd(Path.GetFileNameWithoutExtension(path), path);
                }
            }
        }

        // Garante o SDK e o núcleo do .NET mesmo se o TPA não os listar (host embutido em outro processo).
        foreach (var assembly in new[] { typeof(object).Assembly, typeof(Enumerable).Assembly, typeof(IGameScript).Assembly })
        {
            if (!string.IsNullOrEmpty(assembly.Location))
            {
                byName.TryAdd(Path.GetFileNameWithoutExtension(assembly.Location), assembly.Location);
            }
        }

        var builder = ImmutableArray.CreateBuilder<MetadataReference>(byName.Count);
        foreach (var path in byName.Values)
        {
            try
            {
                builder.Add(MetadataReference.CreateFromFile(path));
            }
            catch (Exception ex) when (ex is IOException or BadImageFormatException or UnauthorizedAccessException)
            {
                // Arquivo que não é assembly gerenciado: ignora.
            }
        }

        return builder.ToImmutable();
    }
}
