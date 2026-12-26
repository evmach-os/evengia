using System.Collections;
using System.Globalization;
using System.Text.Json;
using System.Text.Json.Nodes;
using Evengia.Protocol.V1;

namespace Evengia.FakeEngine;

/// <summary>Conversões entre <c>Value</c> do contrato, objetos do .NET e JSON.</summary>
internal static class FakeValues
{
    public static Value Of(object? value)
    {
        switch (value)
        {
            case null:
                return new Value();
            case Value v:
                return v.Clone();
            case bool b:
                return new Value { BoolValue = b };
            case string s:
                return new Value { StringValue = s };
            case sbyte or byte or short or ushort or int or uint or long:
                return new Value { IntValue = Convert.ToInt64(value, CultureInfo.InvariantCulture) };
            case float or double or decimal or ulong:
                return new Value { DoubleValue = Convert.ToDouble(value, CultureInfo.InvariantCulture) };
            case Vec3 v3:
                return new Value { Vec3Value = v3.Clone() };
            case JsonElement element:
                return OfJson(JsonNode.Parse(element.GetRawText()));
            case JsonNode node:
                return OfJson(node);
            case IEnumerable items:
                {
                    var list = new ValueList();
                    foreach (var item in items)
                    {
                        list.Values.Add(Of(item));
                    }

                    return new Value { ListValue = list };
                }

            default:
                return new Value { StringValue = Convert.ToString(value, CultureInfo.InvariantCulture) ?? string.Empty };
        }
    }

    /// <summary>JSON → Value: números inteiros viram int, reais viram double, [x,y,z] continua lista e {x,y,z} vira Vec3.</summary>
    public static Value OfJson(JsonNode? node)
    {
        switch (node)
        {
            case null:
                return new Value();
            case JsonArray array:
                {
                    var list = new ValueList();
                    foreach (var item in array)
                    {
                        list.Values.Add(OfJson(item));
                    }

                    return new Value { ListValue = list };
                }

            case JsonObject { Count: 3 } point when Vec3Of(point) is { } v3:
                return new Value { Vec3Value = v3 };
            case JsonObject obj:
                return new Value { StringValue = obj.ToJsonString() };
            case JsonValue v when v.TryGetValue<bool>(out var b):
                return new Value { BoolValue = b };
            case JsonValue v when v.TryGetValue<string>(out var s):
                return new Value { StringValue = s };
            case JsonValue v when v.TryGetValue<long>(out var l):
                return new Value { IntValue = l };
            case JsonValue v when v.TryGetValue<double>(out var d):
                return new Value { DoubleValue = d };
            default:
                return new Value { StringValue = node.ToJsonString() };
        }
    }

    public static object? ToObject(Value? value) => value?.KindCase switch
    {
        Value.KindOneofCase.BoolValue => value.BoolValue,
        Value.KindOneofCase.IntValue => value.IntValue,
        Value.KindOneofCase.DoubleValue => value.DoubleValue,
        Value.KindOneofCase.StringValue => value.StringValue,
        Value.KindOneofCase.Vec3Value => new[] { value.Vec3Value.X, value.Vec3Value.Y, value.Vec3Value.Z },
        Value.KindOneofCase.ListValue => value.ListValue.Values.Select(ToObject).ToList(),
        _ => null,
    };

    public static Dictionary<string, object?> ToObjects(IEnumerable<KeyValuePair<string, Value>> map) =>
        map.ToDictionary(kv => kv.Key, kv => ToObject(kv.Value), StringComparer.Ordinal);

    /// <summary>Número do valor (bool vira 0/1, texto numérico é lido), ou nulo.</summary>
    public static double? AsNumber(Value? value) => value?.KindCase switch
    {
        Value.KindOneofCase.IntValue => value.IntValue,
        Value.KindOneofCase.DoubleValue => value.DoubleValue,
        Value.KindOneofCase.BoolValue => value.BoolValue ? 1 : 0,
        Value.KindOneofCase.StringValue when double.TryParse(value.StringValue, NumberStyles.Float, CultureInfo.InvariantCulture, out var d) => d,
        _ => null,
    };

    /// <summary>Verdade do valor: bool, número ≠ 0, texto não vazio e diferente de "false".</summary>
    public static bool IsTruthy(Value? value) => value?.KindCase switch
    {
        Value.KindOneofCase.BoolValue => value.BoolValue,
        Value.KindOneofCase.IntValue => value.IntValue != 0,
        Value.KindOneofCase.DoubleValue => value.DoubleValue != 0,
        Value.KindOneofCase.StringValue => value.StringValue.Length > 0 && value.StringValue != "false",
        Value.KindOneofCase.ListValue => value.ListValue.Values.Count > 0,
        Value.KindOneofCase.Vec3Value => true,
        _ => false,
    };

    public static string Show(Value? value) => value?.KindCase switch
    {
        Value.KindOneofCase.BoolValue => value.BoolValue ? "true" : "false",
        Value.KindOneofCase.IntValue => value.IntValue.ToString(CultureInfo.InvariantCulture),
        Value.KindOneofCase.DoubleValue => value.DoubleValue.ToString("0.###", CultureInfo.InvariantCulture),
        Value.KindOneofCase.StringValue => $"\"{value.StringValue}\"",
        Value.KindOneofCase.Vec3Value => string.Create(CultureInfo.InvariantCulture, $"({value.Vec3Value.X:0.##}; {value.Vec3Value.Y:0.##}; {value.Vec3Value.Z:0.##})"),
        Value.KindOneofCase.ListValue => "[" + string.Join(", ", value.ListValue.Values.Select(Show)) + "]",
        _ => "nulo",
    };

    public static Vec3 V(float x, float y, float z) => new() { X = x, Y = y, Z = z };

    public static Transform At(float x, float y, float z) => new()
    {
        Translation = V(x, y, z),
        Rotation = new Quat { W = 1 },
        Scale = V(1, 1, 1),
    };

    /// <summary>Lê <c>[x,y,z]</c> ou <c>{"x":..,"y":..,"z":..}</c>.</summary>
    public static Vec3? Vec3Of(JsonNode? node)
    {
        if (node is JsonArray { Count: 3 } a)
        {
            return V(a[0]!.GetValue<float>(), a[1]!.GetValue<float>(), a[2]!.GetValue<float>());
        }

        if (node is JsonObject o && o["x"] is not null && o["y"] is not null && o["z"] is not null)
        {
            return V(o["x"]!.GetValue<float>(), o["y"]!.GetValue<float>(), o["z"]!.GetValue<float>());
        }

        return null;
    }

    /// <summary>Lê o JSON de <c>Transform</c> (<c>{"translation":[..],"rotation":[..],"scale":[..]}</c>).</summary>
    public static Transform? TransformOf(JsonNode? node)
    {
        if (node is not JsonObject o)
        {
            return null;
        }

        var t = At(0, 0, 0);
        if (Vec3Of(o["translation"]) is { } translation)
        {
            t.Translation = translation;
        }

        if (o["rotation"] is JsonArray { Count: 4 } r)
        {
            t.Rotation = new Quat { X = r[0]!.GetValue<float>(), Y = r[1]!.GetValue<float>(), Z = r[2]!.GetValue<float>(), W = r[3]!.GetValue<float>() };
        }

        if (Vec3Of(o["scale"]) is { } scale)
        {
            t.Scale = scale;
        }

        return t;
    }
}
