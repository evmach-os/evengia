using System.Globalization;

namespace Evengia.Sdk;

/// <summary>
/// Vetor 3D em metros (ou metros por segundo, newtons...). Eixos da Evengia: Y para cima, mão direita; no modo 2D o
/// plano é XY com <c>z = 0</c>.
/// </summary>
/// <param name="X">Componente X.</param>
/// <param name="Y">Componente Y (para cima).</param>
/// <param name="Z">Componente Z.</param>
public readonly record struct Vec3(float X, float Y, float Z)
{
    /// <summary>(0, 0, 0).</summary>
    public static Vec3 Zero => default;

    /// <summary>(1, 1, 1).</summary>
    public static Vec3 One => new(1f, 1f, 1f);

    /// <summary>(0, 1, 0): para cima.</summary>
    public static Vec3 Up => new(0f, 1f, 0f);

    /// <summary>(1, 0, 0): direita.</summary>
    public static Vec3 Right => new(1f, 0f, 0f);

    /// <summary>(0, 0, -1): frente (convenção de mão direita com Y para cima).</summary>
    public static Vec3 Forward => new(0f, 0f, -1f);

    /// <summary>Comprimento.</summary>
    public float Length => MathF.Sqrt(LengthSquared);

    /// <summary>Comprimento ao quadrado (mais barato para comparar distâncias).</summary>
    public float LengthSquared => (X * X) + (Y * Y) + (Z * Z);

    /// <summary>Vetor na mesma direção com comprimento 1 (zero continua zero).</summary>
    public Vec3 Normalized()
    {
        var len = Length;
        return len > 1e-12f ? this / len : Zero;
    }

    /// <summary>Produto escalar.</summary>
    public static float Dot(Vec3 a, Vec3 b) => (a.X * b.X) + (a.Y * b.Y) + (a.Z * b.Z);

    /// <summary>Produto vetorial (mão direita).</summary>
    public static Vec3 Cross(Vec3 a, Vec3 b) =>
        new((a.Y * b.Z) - (a.Z * b.Y), (a.Z * b.X) - (a.X * b.Z), (a.X * b.Y) - (a.Y * b.X));

    /// <summary>Distância entre dois pontos.</summary>
    public static float Distance(Vec3 a, Vec3 b) => (a - b).Length;

    /// <summary>Interpolação linear (<paramref name="t"/> = 0 dá <paramref name="a"/>, 1 dá <paramref name="b"/>).</summary>
    public static Vec3 Lerp(Vec3 a, Vec3 b, float t) => a + ((b - a) * t);

    /// <summary>Soma.</summary>
    public static Vec3 operator +(Vec3 a, Vec3 b) => new(a.X + b.X, a.Y + b.Y, a.Z + b.Z);

    /// <summary>Diferença.</summary>
    public static Vec3 operator -(Vec3 a, Vec3 b) => new(a.X - b.X, a.Y - b.Y, a.Z - b.Z);

    /// <summary>Oposto.</summary>
    public static Vec3 operator -(Vec3 a) => new(-a.X, -a.Y, -a.Z);

    /// <summary>Escala.</summary>
    public static Vec3 operator *(Vec3 a, float s) => new(a.X * s, a.Y * s, a.Z * s);

    /// <summary>Escala.</summary>
    public static Vec3 operator *(float s, Vec3 a) => a * s;

    /// <summary>Divisão por escalar.</summary>
    public static Vec3 operator /(Vec3 a, float s) => new(a.X / s, a.Y / s, a.Z / s);

    /// <summary>Texto <c>(x; y; z)</c> com ponto decimal invariante.</summary>
    public override string ToString() =>
        string.Create(CultureInfo.InvariantCulture, $"({X:0.###}; {Y:0.###}; {Z:0.###})");
}

/// <summary>Rotação como quatérnio unitário (x, y, z, w). Ângulos no código em radianos.</summary>
/// <param name="X">Componente X.</param>
/// <param name="Y">Componente Y.</param>
/// <param name="Z">Componente Z.</param>
/// <param name="W">Componente escalar.</param>
public readonly record struct Quat(float X, float Y, float Z, float W)
{
    /// <summary>Sem rotação.</summary>
    public static Quat Identity => new(0f, 0f, 0f, 1f);

    /// <summary>Rotação de <paramref name="radians"/> em torno de <paramref name="axis"/> (normalizado aqui).</summary>
    public static Quat FromAxisAngle(Vec3 axis, float radians)
    {
        var n = axis.Normalized();
        var half = radians * 0.5f;
        var s = MathF.Sin(half);
        return new Quat(n.X * s, n.Y * s, n.Z * s, MathF.Cos(half));
    }

    /// <summary>
    /// Rotação a partir de guinada (em torno de Y), arfagem (em torno de X) e rolagem (em torno de Z), em radianos,
    /// aplicadas nessa ordem: guinada, depois arfagem, depois rolagem.
    /// </summary>
    public static Quat FromEuler(float yaw, float pitch, float roll) =>
        FromAxisAngle(Vec3.Up, yaw) * FromAxisAngle(Vec3.Right, pitch) * FromAxisAngle(new Vec3(0f, 0f, 1f), roll);

    /// <summary>Converte graus em radianos.</summary>
    public static float Radians(float degrees) => degrees * (MathF.PI / 180f);

    /// <summary>Quatérnio com norma 1 (identidade se for nulo).</summary>
    public Quat Normalized()
    {
        var len = MathF.Sqrt((X * X) + (Y * Y) + (Z * Z) + (W * W));
        return len > 1e-12f ? new Quat(X / len, Y / len, Z / len, W / len) : Identity;
    }

    /// <summary>Rotação inversa (conjugado de um quatérnio unitário).</summary>
    public Quat Inverse() => new(-X, -Y, -Z, W);

    /// <summary>Gira um vetor.</summary>
    public Vec3 Rotate(Vec3 v)
    {
        var u = new Vec3(X, Y, Z);
        var t = 2f * Vec3.Cross(u, v);
        return v + (W * t) + Vec3.Cross(u, t);
    }

    /// <summary>Composição: aplica <paramref name="b"/> e depois <paramref name="a"/>.</summary>
    public static Quat operator *(Quat a, Quat b) => new(
        (a.W * b.X) + (a.X * b.W) + (a.Y * b.Z) - (a.Z * b.Y),
        (a.W * b.Y) - (a.X * b.Z) + (a.Y * b.W) + (a.Z * b.X),
        (a.W * b.Z) + (a.X * b.Y) - (a.Y * b.X) + (a.Z * b.W),
        (a.W * b.W) - (a.X * b.X) - (a.Y * b.Y) - (a.Z * b.Z));

    /// <summary>Texto <c>(x; y; z; w)</c> com ponto decimal invariante.</summary>
    public override string ToString() =>
        string.Create(CultureInfo.InvariantCulture, $"({X:0.####}; {Y:0.####}; {Z:0.####}; {W:0.####})");
}

/// <summary>Posição, rotação e escala de uma entidade.</summary>
/// <param name="Translation">Posição, m.</param>
/// <param name="Rotation">Rotação.</param>
/// <param name="Scale">Escala por eixo.</param>
public readonly record struct Transform(Vec3 Translation, Quat Rotation, Vec3 Scale)
{
    /// <summary>Na origem, sem rotação, escala 1.</summary>
    public static Transform Identity => new(Vec3.Zero, Quat.Identity, Vec3.One);

    /// <summary>Na posição dada, sem rotação, escala 1.</summary>
    public static Transform At(Vec3 position) => new(position, Quat.Identity, Vec3.One);

    /// <summary>Na posição dada, sem rotação, escala 1.</summary>
    public static Transform At(float x, float y, float z) => At(new Vec3(x, y, z));

    /// <summary>Cópia com outra posição.</summary>
    public Transform WithTranslation(Vec3 translation) => this with { Translation = translation };

    /// <summary>Cópia com outra rotação.</summary>
    public Transform WithRotation(Quat rotation) => this with { Rotation = rotation };

    /// <summary>Leva um ponto do espaço local para o mundo (escala, rotação, translação).</summary>
    public Vec3 TransformPoint(Vec3 local) =>
        Translation + Rotation.Rotate(new Vec3(local.X * Scale.X, local.Y * Scale.Y, local.Z * Scale.Z));

    /// <summary>Texto legível.</summary>
    public override string ToString() => $"pos {Translation}, rot {Rotation}, escala {Scale}";
}

/// <summary>Limites retangulares (mínimo e máximo) do centro de uma câmera 2D.</summary>
/// <param name="MinX">X mínimo.</param>
/// <param name="MinY">Y mínimo (ou Z, na câmera de cima).</param>
/// <param name="MaxX">X máximo.</param>
/// <param name="MaxY">Y máximo (ou Z, na câmera de cima).</param>
public readonly record struct CameraBounds(float MinX, float MinY, float MaxX, float MaxY);
