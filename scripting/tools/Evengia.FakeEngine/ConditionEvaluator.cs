using System.Globalization;
using System.Text;
using Evengia.Protocol.V1;

namespace Evengia.FakeEngine;

/// <summary>O que o avaliador de condições consulta no mundo.</summary>
internal interface IConditionWorld
{
    Value? Var(string name);

    Entity? Entity(string id);

    double Time { get; }

    bool HasItem(string entity, string item);

    string ObjectiveStatus(string id);
}

/// <summary>
/// Avaliador da linguagem de condições (docs/CONTRACTS.md §9) para a FakeEngine: literais (número, texto,
/// true/false), <c>var</c>, <c>alive</c>, <c>dead</c>, <c>pos(...).x/y/z</c>, <c>distance</c>, <c>has</c>,
/// <c>time</c>, <c>objective</c>, <c>material_in</c>/<c>temperature_in</c>/<c>water_depth</c> (0 no mundo falso),
/// aritmética, comparações e <c>and</c>/<c>or</c>/<c>not</c>.
/// </summary>
internal sealed class ConditionEvaluator
{
    private readonly IConditionWorld _world;
    private List<Token> _tokens = [];
    private int _pos;

    public ConditionEvaluator(IConditionWorld world) => _world = world;

    /// <summary>Avalia; devolve a mensagem de erro (em português) se a expressão for inválida.</summary>
    public bool Evaluate(string expression, out string? error)
    {
        error = null;
        try
        {
            _tokens = Tokenize(expression ?? string.Empty);
            _pos = 0;
            if (_tokens.Count == 1)
            {
                throw new FormatException("expressão vazia");
            }

            var value = ParseOr();
            if (Peek.Kind != TokenKind.End)
            {
                throw new FormatException($"sobrou '{Peek.Text}' na posição {Peek.Position + 1}");
            }

            return Truthy(value);
        }
        catch (FormatException ex)
        {
            error = ex.Message;
            return false;
        }
    }

    private Token Peek => _tokens[_pos];

    private Token Next() => _tokens[_pos++];

    private bool Accept(TokenKind kind, string? text = null)
    {
        if (Peek.Kind == kind && (text is null || Peek.Text == text))
        {
            _pos++;
            return true;
        }

        return false;
    }

    private void Expect(TokenKind kind, string text)
    {
        if (!Accept(kind, text))
        {
            throw new FormatException($"esperado '{text}' na posição {Peek.Position + 1}, veio '{Peek.Text}'");
        }
    }

    private object? ParseOr()
    {
        var left = ParseAnd();
        while (Accept(TokenKind.Word, "or"))
        {
            var right = ParseAnd();
            left = Truthy(left) || Truthy(right);
        }

        return left;
    }

    private object? ParseAnd()
    {
        var left = ParseNot();
        while (Accept(TokenKind.Word, "and"))
        {
            var right = ParseNot();
            left = Truthy(left) && Truthy(right);
        }

        return left;
    }

    private object? ParseNot() => Accept(TokenKind.Word, "not") ? !Truthy(ParseNot()) : ParseComparison();

    private object? ParseComparison()
    {
        var left = ParseSum();
        if (Peek.Kind == TokenKind.Op && Peek.Text is "==" or "!=" or ">=" or "<=" or ">" or "<")
        {
            var op = Next().Text;
            var right = ParseSum();
            return Compare(left, op, right);
        }

        return left;
    }

    private object? ParseSum()
    {
        var left = ParseProduct();
        while (Peek.Kind == TokenKind.Op && Peek.Text is "+" or "-")
        {
            var op = Next().Text;
            var right = ParseProduct();
            left = op == "+" ? Number(left) + Number(right) : Number(left) - Number(right);
        }

        return left;
    }

    private object? ParseProduct()
    {
        var left = ParseUnary();
        while (Peek.Kind == TokenKind.Op && Peek.Text is "*" or "/")
        {
            var op = Next().Text;
            var right = ParseUnary();
            left = op == "*" ? Number(left) * Number(right) : Number(left) / Number(right);
        }

        return left;
    }

    private object? ParseUnary() => Accept(TokenKind.Op, "-") ? -Number(ParseUnary()) : ParsePostfix();

    private object? ParsePostfix()
    {
        var value = ParsePrimary();
        while (Accept(TokenKind.Op, "."))
        {
            var member = Next();
            if (member.Kind != TokenKind.Word || value is not Vec3 v)
            {
                throw new FormatException($"'.{member.Text}' só vale depois de pos(...) (x, y ou z)");
            }

            value = member.Text switch
            {
                "x" => (double)v.X,
                "y" => (double)v.Y,
                "z" => (double)v.Z,
                _ => throw new FormatException($"componente desconhecido '.{member.Text}' (use x, y ou z)"),
            };
        }

        return value;
    }

    private object? ParsePrimary()
    {
        var token = Next();
        switch (token.Kind)
        {
            case TokenKind.Number:
                return double.Parse(token.Text, CultureInfo.InvariantCulture);
            case TokenKind.String:
                return token.Text;
            case TokenKind.Op when token.Text == "(":
                {
                    var inner = ParseOr();
                    Expect(TokenKind.Op, ")");
                    return inner;
                }

            case TokenKind.Word when token.Text == "true":
                return true;
            case TokenKind.Word when token.Text == "false":
                return false;
            case TokenKind.Word:
                return Call(token);
            default:
                throw new FormatException(token.Kind == TokenKind.End
                    ? "a expressão terminou no meio"
                    : $"inesperado '{token.Text}' na posição {token.Position + 1}");
        }
    }

    private object? Call(Token name)
    {
        Expect(TokenKind.Op, "(");
        var args = new List<object?>();
        if (!Accept(TokenKind.Op, ")"))
        {
            do
            {
                args.Add(ParseOr());
            }
            while (Accept(TokenKind.Op, ","));
            Expect(TokenKind.Op, ")");
        }

        string Arg(int i)
        {
            if (args.Count <= i || args[i] is not string s)
            {
                throw new FormatException($"{name.Text}(...) espera texto no argumento {i + 1}");
            }

            return s;
        }

        void Count(int n)
        {
            if (args.Count != n)
            {
                throw new FormatException($"{name.Text}(...) espera {n} argumento(s), veio {args.Count}");
            }
        }

        switch (name.Text)
        {
            case "var":
                Count(1);
                return ToPlain(_world.Var(Arg(0))) ?? 0.0;
            case "alive":
                Count(1);
                return _world.Entity(Arg(0)) is { Alive: true };
            case "dead":
                Count(1);
                return _world.Entity(Arg(0)) is not { Alive: true };
            case "pos":
                Count(1);
                return _world.Entity(Arg(0))?.Transform?.Translation?.Clone()
                    ?? throw new FormatException($"pos(\"{Arg(0)}\"): entidade não existe");
            case "distance":
                {
                    Count(2);
                    var a = _world.Entity(Arg(0))?.Transform?.Translation ?? throw new FormatException($"distance: \"{Arg(0)}\" não existe");
                    var b = _world.Entity(Arg(1))?.Transform?.Translation ?? throw new FormatException($"distance: \"{Arg(1)}\" não existe");
                    var (dx, dy, dz) = (a.X - b.X, a.Y - b.Y, a.Z - b.Z);
                    return Math.Sqrt((dx * dx) + (dy * dy) + (dz * dz));
                }

            case "has":
                {
                    Count(2);
                    var entity = _world.Entity(Arg(0));
                    var item = Arg(1);
                    return entity is not null
                        && (_world.HasItem(entity.Id, item) || entity.Tags.Contains(item) || (entity.Props.TryGetValue(item, out var v) && FakeValues.IsTruthy(v)));
                }

            case "time":
                Count(0);
                return _world.Time;
            case "objective":
                Count(1);
                return _world.ObjectiveStatus(Arg(0));
            case "material_in" or "temperature_in":
                Count(2);
                return 0.0;
            case "water_depth":
                Count(1);
                return 0.0;
            default:
                throw new FormatException($"função desconhecida '{name.Text}'");
        }
    }

    private static object? ToPlain(Value? v) => v?.KindCase switch
    {
        Value.KindOneofCase.BoolValue => v.BoolValue,
        Value.KindOneofCase.IntValue => (double)v.IntValue,
        Value.KindOneofCase.DoubleValue => v.DoubleValue,
        Value.KindOneofCase.StringValue => v.StringValue,
        Value.KindOneofCase.Vec3Value => v.Vec3Value,
        _ => null,
    };

    private static bool Compare(object? left, string op, object? right)
    {
        if (left is string || right is string)
        {
            var equal = string.Equals(Convert.ToString(left, CultureInfo.InvariantCulture), Convert.ToString(right, CultureInfo.InvariantCulture), StringComparison.Ordinal);
            return op switch
            {
                "==" => equal,
                "!=" => !equal,
                _ => throw new FormatException($"'{op}' não compara textos"),
            };
        }

        if (left is bool lb && right is bool rb)
        {
            return op switch
            {
                "==" => lb == rb,
                "!=" => lb != rb,
                _ => throw new FormatException($"'{op}' não compara booleanos"),
            };
        }

        var l = Number(left);
        var r = Number(right);
        return op switch
        {
            "==" => Math.Abs(l - r) < 1e-9,
            "!=" => Math.Abs(l - r) >= 1e-9,
            ">=" => l >= r,
            "<=" => l <= r,
            ">" => l > r,
            _ => l < r,
        };
    }

    private static double Number(object? value) => value switch
    {
        double d => d,
        bool b => b ? 1 : 0,
        null => 0,
        string s when double.TryParse(s, NumberStyles.Float, CultureInfo.InvariantCulture, out var d) => d,
        _ => throw new FormatException($"'{value}' não é número"),
    };

    private static bool Truthy(object? value) => value switch
    {
        bool b => b,
        double d => d != 0,
        string s => s.Length > 0,
        null => false,
        _ => true,
    };

    private static List<Token> Tokenize(string text)
    {
        var tokens = new List<Token>();
        var i = 0;
        while (i < text.Length)
        {
            var c = text[i];
            if (char.IsWhiteSpace(c))
            {
                i++;
                continue;
            }

            var start = i;
            if (char.IsDigit(c) || (c == '.' && i + 1 < text.Length && char.IsDigit(text[i + 1])))
            {
                while (i < text.Length && (char.IsDigit(text[i]) || text[i] == '.'))
                {
                    i++;
                }

                tokens.Add(new Token(TokenKind.Number, text[start..i], start));
            }
            else if (char.IsLetter(c) || c == '_')
            {
                while (i < text.Length && (char.IsLetterOrDigit(text[i]) || text[i] == '_'))
                {
                    i++;
                }

                tokens.Add(new Token(TokenKind.Word, text[start..i], start));
            }
            else if (c is '"' or '\'')
            {
                var sb = new StringBuilder();
                i++;
                while (i < text.Length && text[i] != c)
                {
                    if (text[i] == '\\' && i + 1 < text.Length)
                    {
                        i++;
                    }

                    sb.Append(text[i]);
                    i++;
                }

                if (i >= text.Length)
                {
                    throw new FormatException($"texto sem fim começando na posição {start + 1}");
                }

                i++;
                tokens.Add(new Token(TokenKind.String, sb.ToString(), start));
            }
            else
            {
                var two = i + 1 < text.Length ? text.Substring(i, 2) : string.Empty;
                if (two is "==" or "!=" or ">=" or "<=" or "&&" or "||")
                {
                    tokens.Add(two switch
                    {
                        "&&" => new Token(TokenKind.Word, "and", start),
                        "||" => new Token(TokenKind.Word, "or", start),
                        _ => new Token(TokenKind.Op, two, start),
                    });
                    i += 2;
                }
                else if (c is '>' or '<' or '+' or '-' or '*' or '/' or '(' or ')' or ',' or '.')
                {
                    tokens.Add(new Token(TokenKind.Op, c.ToString(), start));
                    i++;
                }
                else if (c == '!')
                {
                    tokens.Add(new Token(TokenKind.Word, "not", start));
                    i++;
                }
                else
                {
                    throw new FormatException($"caractere inesperado '{c}' na posição {start + 1}");
                }
            }
        }

        tokens.Add(new Token(TokenKind.End, "fim", text.Length));
        return tokens;
    }

    private enum TokenKind
    {
        Number,
        String,
        Word,
        Op,
        End,
    }

    private readonly record struct Token(TokenKind Kind, string Text, int Position);
}
