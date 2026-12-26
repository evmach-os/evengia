using System.Collections;
using Proto = Evengia.Protocol.V1;

namespace Evengia.Sdk;

/// <summary>Conversões entre os tipos do SDK e as mensagens geradas do <c>engine.proto</c>.</summary>
internal static class ProtoMap
{
    public static Proto.Vec3 ToProto(Vec3 v) => new() { X = v.X, Y = v.Y, Z = v.Z };

    public static Vec3 FromProto(Proto.Vec3? v) => v is null ? Vec3.Zero : new Vec3(v.X, v.Y, v.Z);

    public static Proto.Quat ToProto(Quat q) => new() { X = q.X, Y = q.Y, Z = q.Z, W = q.W };

    /// <summary>Rotação ausente (ou toda zero) vira identidade.</summary>
    public static Quat FromProto(Proto.Quat? q) =>
        q is null || (q.X == 0 && q.Y == 0 && q.Z == 0 && q.W == 0) ? Quat.Identity : new Quat(q.X, q.Y, q.Z, q.W);

    public static Proto.Transform ToProto(Transform t) => new()
    {
        Translation = ToProto(t.Translation),
        Rotation = ToProto(t.Rotation),
        Scale = ToProto(t.Scale),
    };

    /// <summary>Escala ausente vira (1, 1, 1); rotação ausente vira identidade.</summary>
    public static Transform FromProto(Proto.Transform? t) => t is null
        ? Transform.Identity
        : new Transform(FromProto(t.Translation), FromProto(t.Rotation), t.Scale is null ? Vec3.One : FromProto(t.Scale));

    /// <summary>Objeto do C# → <c>Value</c> do contrato.</summary>
    /// <exception cref="ArgumentException">Tipo sem representação.</exception>
    public static Proto.Value ToProto(object? value)
    {
        switch (value)
        {
            case null:
                return new Proto.Value();
            case Proto.Value v:
                return v.Clone();
            case bool b:
                return new Proto.Value { BoolValue = b };
            case string s:
                return new Proto.Value { StringValue = s };
            case char c:
                return new Proto.Value { StringValue = c.ToString() };
            case sbyte or byte or short or ushort or int or uint or long:
                return new Proto.Value { IntValue = Convert.ToInt64(value, System.Globalization.CultureInfo.InvariantCulture) };
            case ulong ul:
                return ul <= long.MaxValue ? new Proto.Value { IntValue = (long)ul } : new Proto.Value { DoubleValue = ul };
            case float or double or decimal:
                return new Proto.Value { DoubleValue = Convert.ToDouble(value, System.Globalization.CultureInfo.InvariantCulture) };
            case Enum e:
                return new Proto.Value { StringValue = e.ToString() };
            case Vec3 v3:
                return new Proto.Value { Vec3Value = ToProto(v3) };
            case Quat q:
                return ListOf(q.X, q.Y, q.Z, q.W);
            case IDictionary:
                throw new ArgumentException("dicionário não cabe num valor do jogo (o contrato só tem bool, número, texto, Vec3 e lista)");
            case IEnumerable items:
                {
                    var list = new Proto.ValueList();
                    foreach (var item in items)
                    {
                        list.Values.Add(ToProto(item));
                    }

                    return new Proto.Value { ListValue = list };
                }

            default:
                throw new ArgumentException(
                    $"o tipo {value.GetType().Name} não cabe num valor do jogo: use bool, número, texto, enum, Vec3, Quat ou lista");
        }
    }

    /// <summary><c>Value</c> do contrato → objeto (<c>null</c>, bool, long, double, string, Vec3 ou lista).</summary>
    public static object? FromProto(Proto.Value? value)
    {
        if (value is null)
        {
            return null;
        }

        return value.KindCase switch
        {
            Proto.Value.KindOneofCase.BoolValue => value.BoolValue,
            Proto.Value.KindOneofCase.IntValue => value.IntValue,
            Proto.Value.KindOneofCase.DoubleValue => value.DoubleValue,
            Proto.Value.KindOneofCase.StringValue => value.StringValue,
            Proto.Value.KindOneofCase.Vec3Value => FromProto(value.Vec3Value),
            Proto.Value.KindOneofCase.ListValue => value.ListValue.Values.Select(FromProto).ToList().AsReadOnly(),
            _ => null,
        };
    }

    public static Dictionary<string, object?> FromProto(IDictionary<string, Proto.Value> map)
    {
        var result = new Dictionary<string, object?>(map.Count, StringComparer.Ordinal);
        foreach (var (key, value) in map)
        {
            result[key] = FromProto(value);
        }

        return result;
    }

    public static void Fill(IDictionary<string, Proto.Value> target, IEnumerable<KeyValuePair<string, object?>>? source)
    {
        if (source is null)
        {
            return;
        }

        foreach (var (key, value) in source)
        {
            target[key] = ToProto(value);
        }
    }

    private static Proto.Value ListOf(params float[] values)
    {
        var list = new Proto.ValueList();
        foreach (var v in values)
        {
            list.Values.Add(new Proto.Value { DoubleValue = v });
        }

        return new Proto.Value { ListValue = list };
    }
}
