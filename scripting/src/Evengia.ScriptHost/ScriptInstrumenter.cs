using Evengia.Sdk;
using Mono.Cecil;
using Mono.Cecil.Cil;
using Mono.Cecil.Rocks;

namespace Evengia.ScriptHost;

/// <summary>
/// Põe as verificações de <see cref="ScriptGuard"/> no IL já compilado: em toda volta de laço (salto para trás) e na
/// entrada de todo método que chama outro. No IL valem para qualquer forma de escrever: laços, <c>goto</c>, lambdas,
/// iteradores e métodos assíncronos. As linhas do PDB continuam as mesmas.
/// </summary>
internal static class ScriptInstrumenter
{
    /// <summary>Devolve a DLL e o PDB com as verificações.</summary>
    /// <param name="pe">DLL.</param>
    /// <param name="pdb">PDB portátil, ou nulo se ele está dentro da DLL.</param>
    public static (byte[] Pe, byte[]? Pdb) Apply(byte[] pe, byte[]? pdb)
    {
        using var resolver = new DefaultAssemblyResolver();
        resolver.AddSearchDirectory(AppContext.BaseDirectory);
        resolver.AddSearchDirectory(Path.GetDirectoryName(typeof(ScriptGuard).Assembly.Location));
        resolver.AddSearchDirectory(Path.GetDirectoryName(typeof(object).Assembly.Location));
        using var symbols = pdb is null ? null : new MemoryStream(pdb, writable: false);
        using var module = ModuleDefinition.ReadModule(new MemoryStream(pe, writable: false), new ReaderParameters(ReadingMode.Immediate)
        {
            AssemblyResolver = resolver,
            ReadSymbols = true,
            SymbolStream = symbols,
            SymbolReaderProvider = pdb is null ? new EmbeddedReader() : new PortablePdbReaderProvider(),
        });
        var loop = module.ImportReference(typeof(ScriptGuard).GetMethod(nameof(ScriptGuard.Loop)));
        var enter = module.ImportReference(typeof(ScriptGuard).GetMethod(nameof(ScriptGuard.Enter)));
        foreach (var method in module.GetTypes().SelectMany(t => t.Methods).Where(m => m.HasBody))
        {
            Instrument(method.Body, loop, enter);
        }

        using var output = new MemoryStream();
        using var outputSymbols = pdb is null ? null : new MemoryStream();
        module.Write(output, new WriterParameters
        {
            WriteSymbols = true,
            SymbolStream = outputSymbols,
            SymbolWriterProvider = pdb is null ? new EmbeddedWriter() : new PortablePdbWriterProvider(),
        });
        return (output.ToArray(), outputSymbols?.ToArray());
    }

    /// <summary>
    /// O Cecil exige um nome de arquivo até para o PDB de dentro da DLL, e uma DLL em memória não tem nome.
    /// </summary>
    private const string NoFile = "scripts.dll";

    private sealed class EmbeddedReader : ISymbolReaderProvider
    {
        public ISymbolReader GetSymbolReader(ModuleDefinition module, string fileName) =>
            new EmbeddedPortablePdbReaderProvider().GetSymbolReader(module, NoFile);

        public ISymbolReader GetSymbolReader(ModuleDefinition module, Stream symbolStream) => throw new NotSupportedException();
    }

    private sealed class EmbeddedWriter : ISymbolWriterProvider
    {
        public ISymbolWriter GetSymbolWriter(ModuleDefinition module, string fileName) =>
            new EmbeddedPortablePdbWriterProvider().GetSymbolWriter(module, NoFile);

        public ISymbolWriter GetSymbolWriter(ModuleDefinition module, Stream symbolStream) => throw new NotSupportedException();
    }

    private static void Instrument(MethodBody body, MethodReference loop, MethodReference enter)
    {
        // Saltos curtos viram longos enquanto se insere; no fim voltam a ser curtos onde couber.
        body.SimplifyMacros();
        var code = body.Instructions;
        var position = new Dictionary<Instruction, int>(code.Count);
        for (var i = 0; i < code.Count; i++)
        {
            position[code[i]] = i;
        }

        var calls = code.Any(i => i.OpCode.FlowControl == FlowControl.Call);
        var back = code.Where(i => i.Operand switch
        {
            Instruction target => position[target] <= position[i],
            Instruction[] targets => targets.Any(t => position[t] <= position[i]),
            _ => false,
        }).ToList();
        var il = body.GetILProcessor();
        foreach (var jump in back)
        {
            var check = il.Create(OpCodes.Call, loop);
            il.InsertBefore(jump, check);
            Retarget(body, jump, check);
        }

        if (calls)
        {
            il.InsertBefore(code[0], il.Create(OpCodes.Call, enter));
        }

        body.OptimizeMacros();
    }

    /// <summary>Quem ia direto ao salto passa a ir à verificação antes dele.</summary>
    private static void Retarget(MethodBody body, Instruction from, Instruction to)
    {
        foreach (var i in body.Instructions)
        {
            if (i.Operand == from)
            {
                i.Operand = to;
            }
            else if (i.Operand is Instruction[] targets)
            {
                for (var k = 0; k < targets.Length; k++)
                {
                    targets[k] = targets[k] == from ? to : targets[k];
                }
            }
        }

        foreach (var h in body.ExceptionHandlers)
        {
            h.TryStart = h.TryStart == from ? to : h.TryStart;
            h.TryEnd = h.TryEnd == from ? to : h.TryEnd;
            h.FilterStart = h.FilterStart == from ? to : h.FilterStart;
            h.HandlerStart = h.HandlerStart == from ? to : h.HandlerStart;
            h.HandlerEnd = h.HandlerEnd == from ? to : h.HandlerEnd;
        }
    }
}
