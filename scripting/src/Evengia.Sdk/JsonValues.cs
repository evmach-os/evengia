using System.Collections;
using System.Text.Json;
using System.Text.Json.Nodes;

namespace Evengia.Sdk;

/// <summary>
/// Objetos do C# → JSON no formato serde do núcleo Rust (glam: <c>Vec3</c> = <c>[x, y, z]</c>, <c>Quat</c> =
/// <c>[x, y, z, w]</c>; structs = objetos com campos em snake_case). Sem reflexão sobre tipos de script: assim nenhum
/// cache do <c>System.Text.Json</c> segura o assembly de um script depois da recarga.
/// </summary>
internal static class JsonValues
{
    public static readonly JsonSerializerOptions Compact = new() { WriteIndented = false };

    public static JsonNode? ToNode(object? value)
    {
        switch (value)
        {
            case null:
                return null;
            case JsonNode node:
                return node.DeepClone();
            case bool b:
                return JsonValue.Create(b);
            case string s:
                return JsonValue.Create(s);
            case char c:
                return JsonValue.Create(c.ToString());
            case sbyte or byte or short or ushort or int or uint or long:
                return JsonValue.Create(Convert.ToInt64(value, System.Globalization.CultureInfo.InvariantCulture));
            case ulong ul:
                return JsonValue.Create(ul);
            case float f:
                return JsonValue.Create(f);
            case double d:
                return JsonValue.Create(d);
            case decimal m:
                return JsonValue.Create(m);
            case Enum e:
                return JsonValue.Create(e.ToString());
            case Vec3 v:
                return Vec(v);
            case Quat q:
                return new JsonArray(q.X, q.Y, q.Z, q.W);
            case Transform t:
                return TransformNode(t);
            case CameraBounds bounds:
                return new JsonArray(new JsonArray(bounds.MinX, bounds.MinY), new JsonArray(bounds.MaxX, bounds.MaxY));
            case IEnumerable<KeyValuePair<string, object?>> map:
                {
                    var obj = new JsonObject();
                    foreach (var (key, item) in map)
                    {
                        obj[key] = ToNode(item);
                    }

                    return obj;
                }

            case IDictionary dict:
                {
                    var obj = new JsonObject();
                    foreach (DictionaryEntry entry in dict)
                    {
                        obj[Convert.ToString(entry.Key, System.Globalization.CultureInfo.InvariantCulture) ?? string.Empty] = ToNode(entry.Value);
                    }

                    return obj;
                }

            case IEnumerable items:
                {
                    var array = new JsonArray();
                    foreach (var item in items)
                    {
                        array.Add(ToNode(item));
                    }

                    return array;
                }

            default:
                throw new ArgumentException(
                    $"o tipo {value.GetType().Name} não vira JSON de cena: use bool, número, texto, enum, Vec3, Quat, Transform, lista ou dicionário");
        }
    }

    public static JsonArray Vec(Vec3 v) => new(v.X, v.Y, v.Z);

    public static JsonObject TransformNode(Transform t) => new()
    {
        ["translation"] = Vec(t.Translation),
        ["rotation"] = new JsonArray(t.Rotation.X, t.Rotation.Y, t.Rotation.Z, t.Rotation.W),
        ["scale"] = Vec(t.Scale),
    };

    /// <summary>Enum externo do serde: <c>{"Variante": conteúdo}</c>, ou <c>"Variante"</c> sem conteúdo.</summary>
    public static JsonNode Tagged(string variant, JsonNode? payload) =>
        payload is null ? JsonValue.Create(variant) : new JsonObject { [variant] = payload };

    /// <summary>Lê o nome da variante de um enum externo do serde (<c>{"X": ...}</c> ou <c>"X"</c>).</summary>
    public static string VariantOf(JsonNode? node) => node switch
    {
        JsonObject obj when obj.Count == 1 => obj.First().Key,
        JsonValue v when v.TryGetValue<string>(out var s) => s,
        _ => throw new ArgumentException("JSON não é uma variante de enum do serde ({\"Variante\": {...}} ou \"Variante\")"),
    };

    /// <summary>Analisa JSON e devolve mensagem em português quando está mal formado.</summary>
    public static JsonNode? Parse(string json)
    {
        ArgumentNullException.ThrowIfNull(json);
        try
        {
            return JsonNode.Parse(json);
        }
        catch (JsonException ex)
        {
            throw new ArgumentException($"JSON inválido na linha {ex.LineNumber + 1}, posição {ex.BytePositionInLine + 1}", nameof(json), ex);
        }
    }
}
