using System.Collections;
using System.Globalization;

namespace Evengia.Sdk;

/// <summary>
/// Conversões dos valores dinâmicos do jogo (variáveis, dados de eventos, propriedades de entidades). No fio eles são
/// <c>bool</c>, inteiro de 64 bits, <c>double</c>, texto, <see cref="Vec3"/> ou lista; aqui viram <see cref="bool"/>,
/// <see cref="long"/>, <see cref="double"/>, <see cref="string"/>, <see cref="Vec3"/> ou
/// <see cref="IReadOnlyList{T}"/> de <see cref="object"/>, e <see cref="To{T}(object?)"/> converte para o tipo pedido.
/// </summary>
public static class ValueConvert
{
    /// <summary>
    /// Converte um valor do jogo para <typeparamref name="T"/>: números entre si (com arredondamento verificado),
    /// texto ↔ número/booleano (cultura invariante), número ↔ booleano (≠ 0), lista de 3 números → <see cref="Vec3"/>,
    /// texto → enum, listas → <c>T[]</c>/<c>List&lt;T&gt;</c>/<c>IReadOnlyList&lt;T&gt;</c>, qualquer coisa → texto.
    /// </summary>
    /// <exception cref="InvalidCastException">Quando não há conversão.</exception>
    public static T To<T>(object? value) => (T)To(value, typeof(T))!;

    /// <summary>Versão não genérica de <see cref="To{T}(object?)"/>.</summary>
    /// <exception cref="InvalidCastException">Quando não há conversão.</exception>
    public static object? To(object? value, Type type)
    {
        ArgumentNullException.ThrowIfNull(type);
        if (type == typeof(object))
        {
            return value;
        }

        var underlying = Nullable.GetUnderlyingType(type);
        if (underlying is not null)
        {
            return value is null ? null : To(value, underlying);
        }

        if (value is null)
        {
            if (!type.IsValueType)
            {
                return null;
            }

            throw new InvalidCastException($"valor ausente (nulo) não pode virar {Describe(type)}");
        }

        if (type.IsInstanceOfType(value))
        {
            return value;
        }

        try
        {
            return ConvertCore(value, type);
        }
        catch (OverflowException ex)
        {
            throw new InvalidCastException($"{Show(value)} está fora do intervalo de {Describe(type)}", ex);
        }
        catch (Exception ex) when (ex is FormatException or ArgumentException)
        {
            throw new InvalidCastException($"não dá para converter {Show(value)} em {Describe(type)}", ex);
        }
    }

    /// <summary>
    /// Confere se o valor pode ir para o núcleo (bool, número, texto, enum, <see cref="Vec3"/>, <see cref="Quat"/> ou
    /// lista desses) e devolve a forma normalizada (inteiros → <see cref="long"/>, reais → <see cref="double"/>,
    /// enum → nome, lista → <see cref="IReadOnlyList{T}"/>).
    /// </summary>
    /// <exception cref="ArgumentException">Tipo sem representação no contrato.</exception>
    public static object? Normalize(object? value) => ProtoMap.FromProto(ProtoMap.ToProto(value));

    private static object? ConvertCore(object value, Type type)
    {
        if (type == typeof(string))
        {
            return value switch
            {
                bool b => b ? "true" : "false",
                IFormattable f => f.ToString(null, CultureInfo.InvariantCulture),
                IEnumerable list and not string => "[" + string.Join(", ", list.Cast<object?>().Select(Show)) + "]",
                _ => value.ToString(),
            };
        }

        if (type == typeof(bool))
        {
            return value switch
            {
                string s => ParseBool(s),
                IConvertible c when IsNumber(value) => c.ToDouble(CultureInfo.InvariantCulture) != 0,
                _ => throw new InvalidCastException($"não dá para converter {Show(value)} em bool"),
            };
        }

        if (type.IsEnum)
        {
            return value switch
            {
                string s => Enum.Parse(type, s, ignoreCase: true),
                _ when IsNumber(value) => Enum.ToObject(type, Convert.ToInt64(value, CultureInfo.InvariantCulture)),
                _ => throw new InvalidCastException($"não dá para converter {Show(value)} em {type.Name}"),
            };
        }

        if (IsNumericType(type))
        {
            return value switch
            {
                bool b => Convert.ChangeType(b ? 1 : 0, type, CultureInfo.InvariantCulture),
                string s => Convert.ChangeType(double.Parse(s, NumberStyles.Float, CultureInfo.InvariantCulture), type, CultureInfo.InvariantCulture),
                double d when IsIntegerType(type) && d != Math.Floor(d) =>
                    throw new InvalidCastException($"{Show(value)} não é inteiro ({Describe(type)})"),
                float f when IsIntegerType(type) && f != MathF.Floor(f) =>
                    throw new InvalidCastException($"{Show(value)} não é inteiro ({Describe(type)})"),
                IConvertible => Convert.ChangeType(value, type, CultureInfo.InvariantCulture),
                _ => throw new InvalidCastException($"não dá para converter {Show(value)} em {Describe(type)}"),
            };
        }

        if (type == typeof(Vec3))
        {
            if (value is IEnumerable items and not string)
            {
                var n = items.Cast<object?>().Select(v => To<float>(v)).ToArray();
                if (n.Length == 3)
                {
                    return new Vec3(n[0], n[1], n[2]);
                }
            }

            throw new InvalidCastException($"não dá para converter {Show(value)} em Vec3 (esperado Vec3 ou lista de 3 números)");
        }

        if (type == typeof(Quat))
        {
            if (value is IEnumerable items and not string)
            {
                var n = items.Cast<object?>().Select(v => To<float>(v)).ToArray();
                if (n.Length == 4)
                {
                    return new Quat(n[0], n[1], n[2], n[3]);
                }
            }

            throw new InvalidCastException($"não dá para converter {Show(value)} em Quat (esperado lista de 4 números)");
        }

        if (value is IEnumerable source and not string && TryListElementType(type, out var element, out var asArray))
        {
            var converted = source.Cast<object?>().Select(v => To(v, element)).ToList();
            if (asArray)
            {
                var array = Array.CreateInstance(element, converted.Count);
                for (var i = 0; i < converted.Count; i++)
                {
                    array.SetValue(converted[i], i);
                }

                return array;
            }

            var list = (IList)Activator.CreateInstance(typeof(List<>).MakeGenericType(element))!;
            foreach (var item in converted)
            {
                list.Add(item);
            }

            return list;
        }

        throw new InvalidCastException($"não dá para converter {Show(value)} em {Describe(type)}");
    }

    private static bool TryListElementType(Type type, out Type element, out bool asArray)
    {
        if (type.IsArray && type.GetArrayRank() == 1)
        {
            element = type.GetElementType()!;
            asArray = true;
            return true;
        }

        asArray = false;
        if (type.IsGenericType && type.GetGenericArguments().Length == 1)
        {
            var def = type.GetGenericTypeDefinition();
            if (def == typeof(List<>) || def == typeof(IList<>) || def == typeof(IReadOnlyList<>)
                || def == typeof(IEnumerable<>) || def == typeof(ICollection<>) || def == typeof(IReadOnlyCollection<>))
            {
                element = type.GetGenericArguments()[0];
                return true;
            }
        }

        element = typeof(object);
        return false;
    }

    private static bool ParseBool(string s) => s.Trim().ToLowerInvariant() switch
    {
        "true" or "verdadeiro" or "sim" or "1" => true,
        "false" or "falso" or "não" or "nao" or "0" or "" => false,
        _ => throw new FormatException($"\"{s}\" não é booleano"),
    };

    private static bool IsNumber(object value) => IsNumericType(value.GetType());

    private static bool IsNumericType(Type t) =>
        t == typeof(int) || t == typeof(long) || t == typeof(short) || t == typeof(sbyte)
        || t == typeof(uint) || t == typeof(ulong) || t == typeof(ushort) || t == typeof(byte)
        || t == typeof(float) || t == typeof(double) || t == typeof(decimal);

    private static bool IsIntegerType(Type t) =>
        t == typeof(int) || t == typeof(long) || t == typeof(short) || t == typeof(sbyte)
        || t == typeof(uint) || t == typeof(ulong) || t == typeof(ushort) || t == typeof(byte);

    private static string Describe(Type t) => t.Name;

    internal static string Show(object? value) => value switch
    {
        null => "nulo",
        string s => $"\"{s}\"",
        bool b => b ? "true" : "false",
        IFormattable f => f.ToString(null, CultureInfo.InvariantCulture),
        IEnumerable list => "[" + string.Join(", ", list.Cast<object?>().Select(Show)) + "]",
        _ => value.ToString() ?? value.GetType().Name,
    };
}
